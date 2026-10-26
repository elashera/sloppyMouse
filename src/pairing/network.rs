//! One connection per offer, cancellation-aware bounded I/O, no discovery authority.
use super::*;
use crate::peer::PeerLink;
use opaque_ke::CredentialFinalization;
use std::{
    io::{ErrorKind, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const STAGE_TIME: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);
const FRAME_LIMIT: usize = 4096;
static TERMINATED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn terminate(_: libc::c_int) {
    // A signal handler must not lock, allocate, or perform socket/file operations.
    TERMINATED.store(true, Ordering::SeqCst);
}

pub(super) fn cancellation() -> Result<Arc<Cancellation>> {
    #[cfg(unix)]
    {
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = terminate as *const () as libc::sighandler_t;
        unsafe { libc::sigemptyset(&mut action.sa_mask) };
        for signal in [libc::SIGTERM, libc::SIGINT] {
            ensure!(
                unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } == 0,
                "pairing cancellation handler unavailable"
            );
        }
    }
    Ok(Arc::new(Cancellation::default()))
}

#[derive(Default)]
pub(super) struct Cancellation {
    cancelled: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
    deadline: Mutex<Option<Instant>>,
}
impl Cancellation {
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Ok(socket) = self.socket.lock()
            && let Some(socket) = socket.as_ref()
        {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
    fn check(&self) -> Result<()> {
        let deadline = *self
            .deadline
            .lock()
            .map_err(|_| anyhow::anyhow!("cancel state unavailable"))?;
        ensure!(
            !self.cancelled.load(Ordering::SeqCst)
                && !TERMINATED.load(Ordering::SeqCst)
                && deadline.is_none_or(|v| Instant::now() < v),
            "pairing cancelled or expired"
        );
        Ok(())
    }
    fn register(&self, stream: &TcpStream) -> Result<()> {
        self.check()?;
        *self
            .socket
            .lock()
            .map_err(|_| anyhow::anyhow!("cancel state unavailable"))? = Some(stream.try_clone()?);
        if self.check().is_err() {
            self.cancel();
            bail!("pairing cancelled")
        }
        Ok(())
    }
    fn arm(self: &Arc<Self>, deadline: Instant) -> Result<()> {
        *self
            .deadline
            .lock()
            .map_err(|_| anyhow::anyhow!("cancel state unavailable"))? = Some(deadline);
        let cancellation = Arc::clone(self);
        thread::spawn(move || {
            loop {
                if cancellation.cancelled.load(Ordering::SeqCst) {
                    break;
                }
                if TERMINATED.load(Ordering::SeqCst) {
                    cancellation.cancel();
                    break;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    cancellation.cancel();
                    break;
                }
                thread::sleep(left.min(POLL));
            }
        });
        self.check()
    }
    fn stage_deadline(&self) -> Result<Instant> {
        self.check()?;
        Ok(self
            .deadline
            .lock()
            .map_err(|_| anyhow::anyhow!("cancel state unavailable"))?
            .map_or(Instant::now() + STAGE_TIME, |v| {
                v.min(Instant::now() + STAGE_TIME)
            }))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    version: u8,
    session: String,
    role: String,
    host: String,
}
impl Hello {
    fn new(session: &str, role: &str, host: &str) -> Self {
        Self {
            version: 1,
            session: session.to_owned(),
            role: role.to_owned(),
            host: host.to_owned(),
        }
    }
    fn validate(&self, session: &str, role: &str) -> Result<()> {
        ensure!(
            self.version == 1
                && self.session == session
                && hex_id(&self.session)
                && self.role == role
                && agent_config::identifier(&self.host),
            "invalid pairing hello"
        );
        Ok(())
    }
}

pub(super) fn offer(
    store: &storage::Store,
    local: Local,
    cancellation: &Arc<Cancellation>,
) -> Result<()> {
    cancellation.check()?;
    let session = agent_config::random_id()?;
    let code = pake::code();
    let mut offer = pake::Offer::new(&session, &local.metadata.host, &code)?;
    cancellation.arm(offer.deadline)?;
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))?;
    listener.set_nonblocking(true)?;
    event(json!({"state":"offer", "session":session, "code":code,
        "port":listener.local_addr()?.port(), "expires_in":120}))?;
    let (mut stream, address) = loop {
        cancellation.check()?;
        match listener.accept() {
            Ok(pair) => break pair,
            Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(POLL),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    };
    // Accept once, close the listener before parsing anything from the only attempt.
    drop(listener);
    cancellation.register(&stream)?;
    configure(&stream)?;
    let SocketAddr::V4(address) = address else {
        bail!("IPv4 peer required")
    };
    let deadline = cancellation.stage_deadline()?;
    send_json(
        &mut stream,
        &Hello::new(&session, "offer", &local.metadata.host),
        deadline,
        cancellation,
    )?;
    let hello: Hello = receive_json(&mut stream, deadline, cancellation)?;
    hello.validate(&session, "join")?;
    let context = pake::context(&session, &local.metadata.host, &hello.host)?;
    let deadline = cancellation.stage_deadline()?;
    let request = read_frame(&mut stream, deadline, cancellation)?;
    let login = offer.consume(&request, &context)?;
    cancellation.check()?;
    write_frame(
        &mut stream,
        &login.message.serialize(),
        deadline,
        cancellation,
    )?;
    let message = read_frame(&mut stream, deadline, cancellation)?;
    let result = login.state.finish(
        CredentialFinalization::deserialize(&message)?,
        pake::parameters(&context, offer.server_id()),
    )?;
    cancellation.check()?;
    let key = pake::noise_key(&result.session_key, &context)?;
    let mut link = crate::peer::establish_pairing(stream, false, &key, &context)?;
    complete(
        store,
        local,
        &hello.host,
        *address.ip(),
        &mut link,
        false,
        cancellation,
    )
}

pub(super) fn join(
    store: &storage::Store,
    local: Local,
    endpoint: SocketAddrV4,
    session: &str,
    code: &str,
    cancellation: &Arc<Cancellation>,
) -> Result<()> {
    cancellation.arm(Instant::now() + pake::LIFETIME)?;
    valid_endpoint(endpoint)?;
    let mut stream = TcpStream::connect_timeout(&SocketAddr::V4(endpoint), Duration::from_secs(3))?;
    cancellation.register(&stream)?;
    configure(&stream)?;
    let deadline = cancellation.stage_deadline()?;
    let hello: Hello = receive_json(&mut stream, deadline, cancellation)?;
    hello.validate(session, "offer")?;
    let context = pake::context(session, &hello.host, &local.metadata.host)?;
    send_json(
        &mut stream,
        &Hello::new(session, "join", &local.metadata.host),
        deadline,
        cancellation,
    )?;
    let login = pake::client_start(code)?;
    let deadline = cancellation.stage_deadline()?;
    write_frame(
        &mut stream,
        &login.message.serialize(),
        deadline,
        cancellation,
    )?;
    let response = read_frame(&mut stream, deadline, cancellation)?;
    let result = pake::client_finish(
        login.state,
        code,
        &response,
        &context,
        &pake::server_identifier(session, &hello.host),
    )?;
    cancellation.check()?;
    write_frame(
        &mut stream,
        &result.message.serialize(),
        deadline,
        cancellation,
    )?;
    let key = pake::noise_key(&result.session_key, &context)?;
    let mut link = crate::peer::establish_pairing(stream, true, &key, &context)?;
    complete(
        store,
        local,
        &hello.host,
        *endpoint.ip(),
        &mut link,
        true,
        cancellation,
    )
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Material {
    version: u8,
    phase: String,
    pair_id: Option<String>,
    key: Option<[u8; 32]>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    version: u8,
    phase: String,
    pair_id: String,
}
fn confirm(
    link: &mut PeerLink,
    phase: &str,
    pair_id: &str,
    cancellation: &Cancellation,
) -> Result<()> {
    cancellation.check()?;
    let outgoing = Confirmation {
        version: 1,
        phase: phase.to_owned(),
        pair_id: pair_id.to_owned(),
    };
    let incoming: Confirmation =
        serde_json::from_slice(&link.exchange(&serde_json::to_vec(&outgoing)?)?)?;
    ensure!(
        incoming.version == 1 && incoming.phase == phase && incoming.pair_id == pair_id,
        "pairing confirmation mismatch"
    );
    cancellation.check()
}
fn complete(
    store: &storage::Store,
    local: Local,
    peer_host: &str,
    ip: Ipv4Addr,
    link: &mut PeerLink,
    initiator: bool,
    cancellation: &Cancellation,
) -> Result<()> {
    cancellation.check()?;
    // This exchange explicitly confirms the PAKE-derived secure channel in both directions.
    let peer: Metadata =
        serde_json::from_slice(&link.exchange(&serde_json::to_vec(&local.metadata)?)?)?;
    local.metadata.validate_peer(&peer, peer_host)?;
    // Validate destination mappings before generating or writing any durable material.
    agent_configuration(Path::new("/unused"), &local.metadata, &peer, ip)
        .validate_binding(&local.binding)?;
    cancellation.check()?;
    let outgoing = if initiator {
        Material {
            version: 1,
            phase: "material".into(),
            pair_id: None,
            key: None,
        }
    } else {
        let mut key = [0; 32];
        getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("randomness unavailable"))?;
        Material {
            version: 1,
            phase: "material".into(),
            pair_id: Some(agent_config::random_id()?),
            key: Some(key),
        }
    };
    let incoming: Material =
        serde_json::from_slice(&link.exchange(&serde_json::to_vec(&outgoing)?)?)?;
    ensure!(
        incoming.version == 1 && incoming.phase == "material",
        "invalid material response"
    );
    let material = if initiator {
        incoming
    } else {
        ensure!(
            incoming.pair_id.is_none() && incoming.key.is_none(),
            "joiner cannot replace material"
        );
        outgoing
    };
    let pair_id = material.pair_id.context("missing pair ID")?;
    let key = material.key.context("missing durable key")?;
    ensure!(
        hex_id(&pair_id) && key.iter().any(|b| *b != 0),
        "invalid durable pairing material"
    );
    cancellation.check()?;
    let mut stage = store.stage(&local, &peer, ip, &pair_id, &key)?;
    // Once either side can have received ready, a failure is potentially asymmetric.
    let result = (|| {
        confirm(link, "ready", &pair_id, cancellation)?;
        cancellation.check()?;
        let profile = stage.publish()?;
        confirm(link, "committed", &pair_id, cancellation)?;
        cancellation.check()?;
        event(store.load(&profile)?.event("paired"))
    })();
    result.map_err(|_| Uncertain.into())
}

fn configure(stream: &TcpStream) -> Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(POLL))?;
    stream.set_write_timeout(Some(POLL))?;
    Ok(())
}
fn alive(deadline: Instant, cancellation: &Cancellation) -> Result<()> {
    cancellation.check()?;
    ensure!(Instant::now() < deadline, "pairing I/O stage expired");
    Ok(())
}
fn read_exact(
    stream: &mut TcpStream,
    mut bytes: &mut [u8],
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<()> {
    while !bytes.is_empty() {
        alive(deadline, cancellation)?;
        match stream.read(bytes) {
            Ok(0) => bail!("incomplete pairing frame"),
            Ok(count) => bytes = &mut bytes[count..],
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        }
    }
    alive(deadline, cancellation)
}
fn write_all(
    stream: &mut TcpStream,
    mut bytes: &[u8],
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<()> {
    while !bytes.is_empty() {
        alive(deadline, cancellation)?;
        match stream.write(bytes) {
            Ok(0) => bail!("incomplete pairing write"),
            Ok(count) => bytes = &bytes[count..],
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        }
    }
    alive(deadline, cancellation)
}
fn frame_size(header: [u8; 2]) -> Result<usize> {
    let size = usize::from(u16::from_be_bytes(header));
    ensure!(
        (1..=FRAME_LIMIT).contains(&size),
        "invalid pairing frame size"
    );
    Ok(size)
}
fn read_frame(
    stream: &mut TcpStream,
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<Vec<u8>> {
    let mut header = [0; 2];
    read_exact(stream, &mut header, deadline, cancellation)?;
    let mut frame = vec![0; frame_size(header)?];
    read_exact(stream, &mut frame, deadline, cancellation)?;
    Ok(frame)
}
fn write_frame(
    stream: &mut TcpStream,
    bytes: &[u8],
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<()> {
    ensure!(
        (1..=FRAME_LIMIT).contains(&bytes.len()),
        "invalid pairing frame size"
    );
    write_all(
        stream,
        &(bytes.len() as u16).to_be_bytes(),
        deadline,
        cancellation,
    )?;
    write_all(stream, bytes, deadline, cancellation)
}
fn send_json(
    stream: &mut TcpStream,
    value: &impl Serialize,
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<()> {
    write_frame(stream, &serde_json::to_vec(value)?, deadline, cancellation)
}
fn receive_json<T: serde::de::DeserializeOwned>(
    stream: &mut TcpStream,
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<T> {
    Ok(serde_json::from_slice(&read_frame(
        stream,
        deadline,
        cancellation,
    )?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_frames_and_transcript_roles_are_rejected_without_network() {
        assert!(frame_size([0, 0]).is_err());
        assert!(frame_size(4097u16.to_be_bytes()).is_err());
        assert_eq!(frame_size(4096u16.to_be_bytes()).unwrap(), 4096);
        let hello = Hello::new("0123456789abcdef0123456789abcdef", "join", "second");
        assert!(hello.validate(&hello.session, "offer").is_err());
        assert!(
            hello
                .validate("ffffffffffffffffffffffffffffffff", "join")
                .is_err()
        );
    }
    #[test]
    fn cancellation_and_expiry_reject_operations_before_contact() {
        let cancellation = Arc::new(Cancellation::default());
        cancellation.cancel();
        assert!(cancellation.check().is_err());
        let cancellation = Cancellation::default();
        *cancellation.deadline.lock().unwrap() = Some(Instant::now());
        assert!(cancellation.stage_deadline().is_err());
    }
}
