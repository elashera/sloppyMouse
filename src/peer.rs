//! Bounded, pair-secret authenticated transport. Application authorization is separate.
use anyhow::{Context, Result, bail, ensure};
use snow::{Builder, TransportState};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

const NOISE_PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const DEADLINE: Duration = Duration::from_secs(3);
const MAX_FRAME: usize = 4096;
const MAX_PLAINTEXT: usize = 4000;

/// One authenticated connection; any failed exchange permanently invalidates it.
/// TCP initiator ordering never establishes keyboard or mouse ownership.
pub struct PeerLink {
    stream: TcpStream,
    noise: Option<TransportState>,
    initiator: bool,
}

/// Establish exactly one connection attempt, using lexical host IDs for TCP roles.
/// The responder accepts at most one socket. A failed attempt is never retried.
pub fn connect_pair(
    local_id: &str,
    peer_id: &str,
    listen: SocketAddr,
    peer_addr: SocketAddr,
    key: &[u8; 32],
) -> Result<PeerLink> {
    ensure!(
        !local_id.is_empty() && !peer_id.is_empty(),
        "peer IDs must not be empty"
    );
    ensure!(local_id != peer_id, "peer IDs must differ");
    let initiator = local_id < peer_id;
    let stream = if initiator {
        TcpStream::connect_timeout(&peer_addr, DEADLINE).context("peer connection failed")?
    } else {
        let listener = TcpListener::bind(listen).context("peer listener bind failed")?;
        listener
            .set_nonblocking(true)
            .context("peer listener setup failed")?;
        let deadline = Instant::now() + DEADLINE;
        loop {
            let remaining = time_left(deadline)?;
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(remaining.min(Duration::from_millis(10)));
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error).context("peer accept failed"),
            }
        }
    };
    establish(stream, initiator, key, &prologue(local_id, peer_id))
}

/// Keep the saved responder reachable while the initiator spaces out its searches.
pub(crate) fn listen_saved(
    local_id: &str,
    peer_id: &str,
    listen: SocketAddr,
    key: &[u8; 32],
    mut active: impl FnMut() -> Result<bool>,
) -> Result<PeerLink> {
    ensure!(
        local_id > peer_id && !peer_id.is_empty(),
        "invalid responder IDs"
    );
    let listener = TcpListener::bind(listen)?;
    listener.set_nonblocking(true)?;
    while active()? {
        match listener.accept() {
            Ok((stream, _)) => return establish(stream, false, key, &prologue(local_id, peer_id)),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100))
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    bail!("session ended")
}

fn prologue(local_id: &str, peer_id: &str) -> Vec<u8> {
    let (first, second) = if local_id < peer_id {
        (local_id, peer_id)
    } else {
        (peer_id, local_id)
    };
    let mut bytes = b"sloppymouse/peer/v1".to_vec();
    for id in [first, second] {
        bytes.extend_from_slice(&(id.len() as u64).to_be_bytes());
        bytes.extend_from_slice(id.as_bytes());
    }
    bytes
}

/// Pairing-only caller supplies a separate transcript; follower prologue is unchanged.
#[cfg(unix)]
pub(crate) fn establish_pairing(
    stream: TcpStream,
    initiator: bool,
    key: &[u8; 32],
    context: &[u8],
) -> Result<PeerLink> {
    ensure!(
        context.starts_with(b"sloppymouse/pairing/v1"),
        "invalid pairing domain"
    );
    establish(stream, initiator, key, context)
}

fn establish(
    mut stream: TcpStream,
    initiator: bool,
    key: &[u8; 32],
    context: &[u8],
) -> Result<PeerLink> {
    stream
        .set_nonblocking(false)
        .context("peer socket blocking setup failed")?;
    stream
        .set_nodelay(true)
        .context("peer socket setup failed")?;
    let builder = Builder::new(
        NOISE_PATTERN
            .parse()
            .context("unsupported peer Noise pattern")?,
    )
    .psk(0, key)
    .context("peer secret setup failed")?
    .prologue(context)
    .context("peer context setup failed")?;
    let mut handshake = if initiator {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
    .context("peer handshake setup failed")?;
    let deadline = Instant::now() + DEADLINE;
    let mut buffer = [0; MAX_FRAME];
    if initiator {
        let size = handshake
            .write_message(&[], &mut buffer)
            .context("peer handshake encoding failed")?;
        write_frame(&mut stream, &buffer[..size], deadline)?;
    }
    let frame = read_frame(&mut stream, deadline)?;
    let size = handshake
        .read_message(&frame, &mut buffer)
        .context("peer handshake authentication failed")?;
    ensure!(size == 0, "peer handshake payload must be empty");
    if !initiator {
        let size = handshake
            .write_message(&[], &mut buffer)
            .context("peer handshake encoding failed")?;
        write_frame(&mut stream, &buffer[..size], deadline)?;
    }
    let noise = handshake
        .into_transport_mode()
        .context("peer handshake incomplete")?;
    Ok(PeerLink {
        stream,
        noise: Some(noise),
        initiator,
    })
}

impl PeerLink {
    /// Exchange one encrypted message each way within one absolute deadline.
    /// No application action is interpreted here, and a failure never permits retry.
    pub fn exchange(&mut self, outgoing: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            self.noise.is_some(),
            "peer link is unusable after a failed exchange"
        );
        let result = self.exchange_once(outgoing);
        if result.is_err() {
            self.noise = None;
            let _ = self.stream.shutdown(Shutdown::Both);
        }
        result
    }

    fn exchange_once(&mut self, outgoing: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            outgoing.len() <= MAX_PLAINTEXT,
            "peer plaintext exceeds 4000 bytes"
        );
        let deadline = Instant::now() + DEADLINE;
        let noise = self.noise.as_mut().context("peer link is unusable")?;
        let mut ciphertext = [0; MAX_FRAME];
        if self.initiator {
            let size = noise
                .write_message(outgoing, &mut ciphertext)
                .context("peer encryption failed")?;
            write_frame(&mut self.stream, &ciphertext[..size], deadline)?;
        }
        let frame = read_frame(&mut self.stream, deadline)?;
        let mut plaintext = [0; MAX_FRAME];
        let size = noise
            .read_message(&frame, &mut plaintext)
            .context("peer message authentication failed")?;
        ensure!(size <= MAX_PLAINTEXT, "peer plaintext exceeds 4000 bytes");
        if !self.initiator {
            let size = noise
                .write_message(outgoing, &mut ciphertext)
                .context("peer encryption failed")?;
            write_frame(&mut self.stream, &ciphertext[..size], deadline)?;
        }
        Ok(plaintext[..size].to_vec())
    }
}

fn time_left(deadline: Instant) -> Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    ensure!(!remaining.is_zero(), "peer I/O deadline expired");
    Ok(remaining)
}

fn read_exact_until(
    stream: &mut TcpStream,
    mut buffer: &mut [u8],
    deadline: Instant,
) -> Result<()> {
    while !buffer.is_empty() {
        stream
            .set_read_timeout(Some(time_left(deadline)?))
            .context("peer read deadline setup failed")?;
        match stream.read(buffer) {
            Ok(0) => bail!("peer connection closed before complete frame"),
            Ok(size) => buffer = &mut buffer[size..],
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error).context("peer frame read failed"),
        }
    }
    time_left(deadline)?;
    Ok(())
}

fn write_all_until(stream: &mut TcpStream, mut buffer: &[u8], deadline: Instant) -> Result<()> {
    while !buffer.is_empty() {
        stream
            .set_write_timeout(Some(time_left(deadline)?))
            .context("peer write deadline setup failed")?;
        match stream.write(buffer) {
            Ok(0) => bail!("peer connection closed before frame write"),
            Ok(size) => buffer = &buffer[size..],
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error).context("peer frame write failed"),
        }
    }
    time_left(deadline)?;
    Ok(())
}

fn read_frame(stream: &mut TcpStream, deadline: Instant) -> Result<Vec<u8>> {
    let mut header = [0; 2];
    read_exact_until(stream, &mut header, deadline)?;
    let size = usize::from(u16::from_be_bytes(header));
    ensure!(
        (16..=MAX_FRAME).contains(&size),
        "peer ciphertext frame length is invalid"
    );
    let mut frame = vec![0; size];
    read_exact_until(stream, &mut frame, deadline)?;
    Ok(frame)
}

fn write_frame(stream: &mut TcpStream, frame: &[u8], deadline: Instant) -> Result<()> {
    ensure!(
        (16..=MAX_FRAME).contains(&frame.len()),
        "peer ciphertext frame length is invalid"
    );
    write_all_until(stream, &(frame.len() as u16).to_be_bytes(), deadline)?;
    write_all_until(stream, frame, deadline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn sockets() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (client, listener.accept().unwrap().0)
    }

    #[test]
    fn rejects_oversized_frame_before_reading_body() {
        let (mut client, mut server) = sockets();
        server.write_all(&4097u16.to_be_bytes()).unwrap();
        assert!(read_frame(&mut client, Instant::now() + Duration::from_millis(50)).is_err());
    }

    #[test]
    fn rejects_truncated_frame() {
        let (mut client, mut server) = sockets();
        server.write_all(&[0, 16, 1]).unwrap();
        drop(server);
        assert!(read_frame(&mut client, Instant::now() + Duration::from_millis(50)).is_err());
    }

    #[test]
    fn trickle_cannot_extend_absolute_frame_deadline() {
        let (mut client, mut server) = sockets();
        let writer = thread::spawn(move || {
            server.write_all(&100u16.to_be_bytes()).unwrap();
            for _ in 0..20 {
                if server.write_all(&[1]).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        let start = Instant::now();
        assert!(read_frame(&mut client, start + Duration::from_millis(60)).is_err());
        assert!(start.elapsed() < Duration::from_millis(300));
        drop(client);
        writer.join().unwrap();
    }
    fn links() -> (PeerLink, PeerLink) {
        let (client, server) = sockets();
        let context = prologue("a", "b");
        let responder = thread::spawn(move || establish(server, false, &[7; 32], &context));
        let initiator = establish(client, true, &[7; 32], &prologue("a", "b")).unwrap();
        (initiator, responder.join().unwrap().unwrap())
    }

    #[test]
    fn authentication_failure_permanently_poisons_link() {
        let (mut client, mut server) = links();
        write_frame(&mut server.stream, &[0; 16], Instant::now() + DEADLINE).unwrap();
        assert!(client.exchange(b"request").is_err());
        assert!(client.noise.is_none());
        assert!(client.exchange(b"retry").is_err());
    }

    #[test]
    fn framing_failure_permanently_poisons_link() {
        let (mut client, mut server) = links();
        server.stream.write_all(&4097u16.to_be_bytes()).unwrap();
        assert!(client.exchange(b"request").is_err());
        assert!(client.noise.is_none());
        assert!(client.exchange(b"retry").is_err());
    }

    #[test]
    fn truncated_transport_frame_permanently_poisons_link() {
        let (mut client, mut server) = links();
        server.stream.write_all(&[0, 16, 1]).unwrap();
        // Drain the request first so closing with unread data does not substitute
        // a TCP reset for the truncated-frame EOF being exercised.
        let worker = thread::spawn(move || {
            read_frame(&mut server.stream, Instant::now() + DEADLINE).unwrap();
            drop(server);
        });
        assert!(client.exchange(b"request").is_err());
        assert!(client.noise.is_none());
        assert!(client.exchange(b"retry").is_err());
        worker.join().unwrap();
    }

    #[test]
    fn rejects_authenticated_oversized_plaintext() {
        let (mut client, mut server) = links();
        let mut buffer = [0; MAX_FRAME];
        let size = server
            .noise
            .as_mut()
            .unwrap()
            .write_message(&[0; 4001], &mut buffer)
            .unwrap();
        write_frame(
            &mut server.stream,
            &buffer[..size],
            Instant::now() + DEADLINE,
        )
        .unwrap();
        assert!(client.exchange(b"request").is_err());
        assert!(client.noise.is_none());
        assert!(client.exchange(b"retry").is_err());
    }

    #[test]
    fn rejects_application_payload_during_handshake() {
        let (mut client, server) = sockets();
        let context = prologue("a", "b");
        let responder = thread::spawn(move || establish(server, false, &[7; 32], &context));
        let context = prologue("a", "b");
        let mut handshake = Builder::new(NOISE_PATTERN.parse().unwrap())
            .psk(0, &[7; 32])
            .unwrap()
            .prologue(&context)
            .unwrap()
            .build_initiator()
            .unwrap();
        let mut buffer = [0; MAX_FRAME];
        let size = handshake
            .write_message(b"not a hello", &mut buffer)
            .unwrap();
        write_frame(&mut client, &buffer[..size], Instant::now() + DEADLINE).unwrap();
        assert!(responder.join().unwrap().is_err());
    }

    #[test]
    fn prologue_is_order_independent_but_unambiguous() {
        assert_eq!(prologue("a", "bc"), prologue("bc", "a"));
        assert_ne!(prologue("a", "bc"), prologue("ab", "c"));
    }
}
