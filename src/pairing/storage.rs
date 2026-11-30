//! Descriptor-relative managed storage. Pathnames are never used after acquisition
//! to read, replace, or remove profile contents, even if a parent is renamed.
use super::*;
use std::{
    cell::RefCell,
    ffi::{CStr, CString, OsStr},
    fs::{File, Metadata as FileMetadata, OpenOptions},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
};

const STAGED_TRANSFER: &str = ".pending-transfer.tmp";
const PENDING_TRANSFER: &str = "pending-transfer.json";
const FILES: [&str; 4] = ["pair.key", "binding.json", "agent.json", "pair.json"];
const DIRECTORY_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

struct Directory {
    file: File,
}
impl Directory {
    fn metadata(&self) -> Result<FileMetadata> {
        Ok(self.file.metadata()?)
    }
    fn has_child(&self, name: &str) -> Result<bool> {
        let name = child_name(OsStr::new(name))?;
        let mut metadata: libc::stat = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                &mut metadata,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(false);
        }
        Err(error.into())
    }
    fn identity(&self) -> Result<(u64, u64)> {
        let metadata = self.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }
    fn ancestor(&self) -> Result<()> {
        let metadata = self.metadata()?;
        ensure!(metadata.is_dir(), "store ancestor must be a directory");
        let mode = metadata.permissions().mode();
        let uid = unsafe { libc::geteuid() };
        let sticky_system_temp = metadata.uid() == 0 && mode & 0o1000 != 0;
        ensure!(
            (metadata.uid() == uid || metadata.uid() == 0)
                && (mode & 0o022 == 0 || sticky_system_temp),
            "unsafe store ancestor ownership or permissions"
        );
        Ok(())
    }
    fn private(&self) -> Result<()> {
        self.ancestor()?;
        let metadata = self.metadata()?;
        ensure!(
            metadata.uid() == unsafe { libc::geteuid() }
                && metadata.permissions().mode() & 0o777 == 0o700,
            "managed directory must be private and owned by this user"
        );
        Ok(())
    }
    fn open_directory(&self, name: &OsStr) -> Result<Self> {
        let name = child_name(name)?;
        // O_DIRECTORY and O_NOFOLLOW apply to the actual opened object, not a pathname precheck.
        let fd = unsafe { libc::openat(self.file.as_raw_fd(), name.as_ptr(), DIRECTORY_FLAGS) };
        Ok(Self {
            file: file_from_fd(fd)?,
        })
    }
    fn create_directory(&self, name: &OsStr) -> Result<Self> {
        let child = child_name(name)?;
        ensure!(
            unsafe { libc::mkdirat(self.file.as_raw_fd(), child.as_ptr(), 0o700) } == 0,
            "create private managed directory failed"
        );
        let directory = self.open_directory(name)?;
        directory.private()?;
        Ok(directory)
    }
    fn same_child(&self, name: &OsStr, expected: &Self) -> Result<()> {
        let actual = self.open_directory(name)?;
        actual.private()?;
        ensure!(
            actual.identity()? == expected.identity()?,
            "managed directory identity changed"
        );
        Ok(())
    }
    fn read_private(&self, name: &str, limit: u64) -> Result<Vec<u8>> {
        let name = child_name(OsStr::new(name))?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        let file = file_from_fd(fd)?;
        validate_private_file(&file, limit)?;
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= limit, "oversized managed file");
        Ok(bytes)
    }
    fn create_private(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let name = child_name(OsStr::new(name))?;
        let fd = unsafe {
            libc::openat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        let mut file = file_from_fd(fd)?;
        validate_private_file(&file, 0)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    }
    fn unlink_file(&self, name: &str) -> Result<()> {
        let name = child_name(OsStr::new(name))?;
        ensure!(
            unsafe { libc::unlinkat(self.file.as_raw_fd(), name.as_ptr(), 0) } == 0,
            "remove managed file failed"
        );
        Ok(())
    }
    fn unlink_directory(&self, name: &str, expected: &Self) -> Result<()> {
        self.same_child(OsStr::new(name), expected)?;
        let name = child_name(OsStr::new(name))?;
        // unlinkat never follows a replaced directory or symlink. AT_REMOVEDIR cannot
        // remove contents from a different target if its name changes after same_child.
        ensure!(
            unsafe { libc::unlinkat(self.file.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) }
                == 0,
            "remove managed directory failed"
        );
        Ok(())
    }
    fn rename_new(&self, source: &str, target: &str) -> Result<()> {
        let source = child_name(OsStr::new(source))?;
        let target = child_name(OsStr::new(target))?;
        let fd = self.file.as_raw_fd();
        #[cfg(target_os = "macos")]
        let result = unsafe {
            libc::renameatx_np(fd, source.as_ptr(), fd, target.as_ptr(), libc::RENAME_EXCL)
        };
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                fd,
                source.as_ptr(),
                fd,
                target.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        bail!("exclusive managed publication unavailable on this platform");
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        ensure!(result == 0, "exclusive managed publication failed");
        Ok(())
    }
    fn replace_file(&self, source: &str, destination: &Directory, target: &str) -> Result<()> {
        let source = child_name(OsStr::new(source))?;
        let target = child_name(OsStr::new(target))?;
        let fd = self.file.as_raw_fd();
        // Both parent descriptors are pinned. A replaced target
        // symlink is replaced as a leaf, never traversed to its destination.
        ensure!(
            unsafe {
                libc::renameat(
                    fd,
                    source.as_ptr(),
                    destination.file.as_raw_fd(),
                    target.as_ptr(),
                )
            } == 0,
            "replace managed runtime configuration failed"
        );
        Ok(())
    }
    fn sync(&self) -> Result<()> {
        Ok(self.file.sync_all()?)
    }
    fn profile_entries(&self) -> Result<()> {
        // Open '.' relative to the descriptor to get an independent directory offset;
        // this constant cannot redirect enumeration through a replaced public path.
        let fd = unsafe { libc::openat(self.file.as_raw_fd(), c".".as_ptr(), DIRECTORY_FLAGS) };
        let file = file_from_fd(fd)?;
        let raw = unsafe { libc::fdopendir(file.as_raw_fd()) };
        ensure!(!raw.is_null(), "read managed directory failed");
        // fdopendir now owns this descriptor; closedir below closes it exactly once.
        std::mem::forget(file);
        let directory = DirectoryReader(raw);
        let mut count = 0usize;
        loop {
            clear_errno();
            let entry = unsafe { libc::readdir(directory.0) };
            if entry.is_null() {
                ensure!(
                    io::Error::last_os_error().raw_os_error() == Some(0),
                    "read managed directory failed"
                );
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            if name == PENDING_TRANSFER.as_bytes() || name == STAGED_TRANSFER.as_bytes() {
                continue;
            }
            count += 1;
            ensure!(
                count <= FILES.len() && FILES.iter().any(|expected| expected.as_bytes() == name),
                "unexpected managed profile files"
            );
        }
        ensure!(count == FILES.len(), "incomplete managed profile");
        Ok(())
    }
}
struct DirectoryReader(*mut libc::DIR);
impl Drop for DirectoryReader {
    fn drop(&mut self) {
        unsafe {
            libc::closedir(self.0);
        }
    }
}
fn clear_errno() {
    #[cfg(target_os = "macos")]
    unsafe {
        *libc::__error() = 0;
    }
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = 0;
    }
}
fn child_name(name: &OsStr) -> Result<CString> {
    let bytes = name.as_bytes();
    ensure!(
        !bytes.is_empty() && bytes != b"." && bytes != b".." && !bytes.contains(&b'/'),
        "invalid managed child name"
    );
    Ok(CString::new(bytes)?)
}
fn file_from_fd(fd: RawFd) -> Result<File> {
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn validate_private_file(file: &File, limit: u64) -> Result<()> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.len() <= limit
            && metadata.nlink() == 1
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.permissions().mode() & 0o777 == 0o600,
        "unsafe managed file type, ownership, mode, hardlink or size"
    );
    Ok(())
}

/// Acquire every ancestor from an already-open '/', never by reopening a built path.
/// Creating missing private components is allowed only after successful authentication.
fn walk_root(path: &Path, create: bool) -> Result<Option<Directory>> {
    absolute_path(path)?;
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(DIRECTORY_FLAGS);
    let mut directory = Directory {
        file: options.open("/")?,
    };
    directory.ancestor()?;
    for component in path.components() {
        let Component::Normal(name) = component else {
            continue;
        };
        directory = match directory.open_directory(name) {
            Ok(next) => next,
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                if !create {
                    return Ok(None);
                }
                directory.create_directory(name)?
            }
            Err(error) => return Err(error),
        };
        directory.ancestor()?;
    }
    directory.private()?;
    Ok(Some(directory))
}

pub(super) struct Store {
    root: PathBuf,
    root_handle: RefCell<Option<Arc<Directory>>>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    pair_id: String,
    local: Metadata,
    peer: Metadata,
}
pub(super) struct Profile {
    path: PathBuf,
    name: String,
    root: Arc<Directory>,
    directory: Directory,
    record: Record,
    binding: Config,
    key: [u8; 32],
    config: agent_config::AgentConfig,
}
// One active saved session per directory. Preparation may atomically refresh
// agent.json while this descriptor and the original trust settings stay pinned.
pub(crate) struct ManagedSession(Profile);
impl ManagedSession {
    pub(crate) fn settings(&self) -> (agent_config::AgentConfig, Config, [u8; 32]) {
        (self.0.config.clone(), self.0.binding.clone(), self.0.key)
    }
    pub(crate) fn open(config: &Path) -> Result<Self> {
        let path = config.parent().context("missing profile")?;
        ensure!(
            config == path.join("agent.json"),
            "expected a managed saved pair"
        );
        let store = Store::new(path.parent().context("missing pair store")?)?;
        let profile = store.load(path)?;
        profile.lock_session()?;
        profile.bound()?;
        // No write could have been queued from an unpublished transfer.
        if profile.directory.has_child(STAGED_TRANSFER)? {
            profile.directory.unlink_file(STAGED_TRANSFER)?;
        }
        Ok(Self(profile))
    }
}
impl crate::agent::SavedSession for ManagedSession {
    fn peer_address(&self) -> Result<SocketAddr> {
        let bytes = self.0.directory.read_private("agent.json", 65536)?;
        self.0
            .config
            .refreshed_peer(serde_json::from_slice(&bytes)?)
    }

    fn pending(&self) -> Result<Option<crate::follow::Request>> {
        if !self.0.directory.has_child(PENDING_TRANSFER)? {
            return Ok(None);
        }
        let bytes = self.0.directory.read_private(PENDING_TRANSFER, 4096)?;
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    fn record(&self, request: &crate::follow::Request) -> Result<()> {
        self.0
            .directory
            .create_private(STAGED_TRANSFER, &serde_json::to_vec(request)?)?;
        self.0
            .directory
            .rename_new(STAGED_TRANSFER, PENDING_TRANSFER)?;
        self.0.directory.sync()
    }

    fn clear(&self, id: &str) -> Result<()> {
        if let Some(pending) = self.pending()? {
            ensure!(
                pending.id == id,
                "different transfer is awaiting verification"
            );
            self.0.directory.unlink_file(PENDING_TRANSFER)?;
            self.0.directory.sync()?;
        }
        Ok(())
    }
}

impl Profile {
    fn lock_session(&self) -> Result<()> {
        ensure!(
            unsafe {
                libc::flock(
                    self.directory.file.as_raw_fd(),
                    libc::LOCK_EX | libc::LOCK_NB,
                )
            } == 0,
            "another saved pair session is active"
        );
        Ok(())
    }
    pub(super) fn event(&self, state: &str) -> serde_json::Value {
        json!({"state":state,"profile":self.path,"config":self.path.join("agent.json"),
            "local_service":self.record.local.service,"peer_service":self.record.peer.service,
            "local_port":self.record.local.port,"peer_port":self.record.peer.port,"peer_host":self.record.peer.host})
    }
    fn bound(&self) -> Result<()> {
        self.root
            .same_child(OsStr::new(&self.name), &self.directory)
    }
}
impl Store {
    pub(super) fn new(path: &Path) -> Result<Self> {
        absolute_path(path)?;
        ensure!(
            path.parent().is_some() && path != Path::new("/"),
            "invalid store root"
        );
        let root_handle = walk_root(path, false)?.map(Arc::new);
        Ok(Self {
            root: path.to_owned(),
            root_handle: RefCell::new(root_handle),
        })
    }
    fn root(&self, create: bool) -> Result<Arc<Directory>> {
        if let Some(root) = self.root_handle.borrow().as_ref() {
            root.private()?;
            return Ok(Arc::clone(root));
        }
        let root =
            Arc::new(walk_root(&self.root, create)?.context("managed store does not exist")?);
        *self.root_handle.borrow_mut() = Some(Arc::clone(&root));
        Ok(root)
    }
    fn root_bound(&self, root: &Directory) -> Result<()> {
        let current = walk_root(&self.root, false)?.context("managed root moved")?;
        ensure!(
            current.identity()? == root.identity()?,
            "managed root identity changed"
        );
        Ok(())
    }
    fn profile_name(&self, profile: &Path) -> Result<String> {
        absolute_path(profile)?;
        ensure!(
            profile.parent() == Some(self.root.as_path()),
            "profile is not a managed direct child"
        );
        let name = profile
            .file_name()
            .and_then(|v| v.to_str())
            .context("invalid managed profile name")?;
        ensure!(hex_id(name), "invalid managed profile name");
        Ok(name.to_owned())
    }
    pub(super) fn load(&self, profile: &Path) -> Result<Profile> {
        let name = self.profile_name(profile)?;
        let root = self.root(false)?;
        self.root_bound(&root)?;
        let directory = root.open_directory(OsStr::new(&name))?;
        directory.private()?;
        let loaded = self.load_pinned(profile.to_owned(), name, root, directory)?;
        loaded.bound()?;
        self.root_bound(&loaded.root)?;
        Ok(loaded)
    }
    fn load_pinned(
        &self,
        path: PathBuf,
        name: String,
        root: Arc<Directory>,
        directory: Directory,
    ) -> Result<Profile> {
        directory.private()?;
        directory.profile_entries()?;
        let record: Record = serde_json::from_slice(&directory.read_private("pair.json", 8192)?)?;
        ensure!(
            record.version == 1 && record.pair_id == name && hex_id(&record.pair_id),
            "invalid managed record"
        );
        record
            .local
            .validate_peer(&record.peer, &record.peer.host)?;
        let key = directory.read_private("pair.key", 32)?;
        ensure!(
            key.len() == 32 && key.iter().any(|b| *b != 0),
            "invalid managed key"
        );
        let binding: Config =
            serde_json::from_slice(&directory.read_private("binding.json", 65536)?)?;
        let config: agent_config::AgentConfig =
            serde_json::from_slice(&directory.read_private("agent.json", 65536)?)?;
        config.validate_binding(&binding)?;
        ensure!(
            config.binding == path.join("binding.json")
                && config.key == path.join("pair.key")
                && config.peer_host == record.peer.host
                && config.local_channel == record.local.channel
                && config.peer_channel == record.peer.channel,
            "managed configuration mismatch"
        );
        ensure!(
            config.listen
                == SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, record.local.port))
                && config.peer.port() == record.peer.port
                && config.peer.is_ipv4(),
            "managed endpoint mismatch"
        );
        let SocketAddr::V4(endpoint) = config.peer else {
            bail!("IPv4 peer required")
        };
        valid_endpoint(endpoint)?;
        ensure!(
            binding.local_host == record.local.host
                && binding.group == record.local.group
                && binding.keyboard.logical_id == record.local.keyboard
                && binding.mouse.logical_id == record.local.mouse
                && binding
                    .mouse
                    .expected_unit_id
                    .eq_ignore_ascii_case(&record.local.unit),
            "managed binding mismatch"
        );
        Ok(Profile {
            path,
            name,
            root,
            directory,
            record,
            binding,
            key: key
                .try_into()
                .map_err(|_| anyhow::anyhow!("invalid managed key length"))?,
            config,
        })
    }
    pub(super) fn stage(
        &self,
        local: &Local,
        peer: &Metadata,
        ip: Ipv4Addr,
        pair_id: &str,
        key: &[u8; 32],
    ) -> Result<Stage> {
        ensure!(
            hex_id(pair_id) && key.iter().any(|b| *b != 0),
            "invalid pairing material"
        );
        local.metadata.validate_peer(peer, &peer.host)?;
        let root = self.root(true)?;
        self.root_bound(&root)?;
        ensure!(!root.has_child(pair_id)?, "profile already exists");
        let staging_name = format!(".pending-{}", agent_config::random_id()?);
        let directory = root.create_directory(OsStr::new(&staging_name))?;
        let stage = Stage {
            root,
            directory,
            staging_name,
            final_name: pair_id.to_owned(),
            final_path: self.root.join(pair_id),
            published: false,
        };
        let config = agent_configuration(&stage.final_path, &local.metadata, peer, ip);
        config.validate_binding(&local.binding)?;
        let record = Record {
            version: 1,
            pair_id: pair_id.to_owned(),
            local: local.metadata.clone(),
            peer: peer.clone(),
        };
        for (name, bytes) in [
            ("pair.key", key.to_vec()),
            ("binding.json", serde_json::to_vec_pretty(&local.binding)?),
            ("agent.json", serde_json::to_vec_pretty(&config)?),
            ("pair.json", serde_json::to_vec_pretty(&record)?),
        ] {
            stage.directory.create_private(name, &bytes)?;
            stage.directory.read_private(name, 65536)?;
        }
        stage.directory.sync()?;
        Ok(stage)
    }
    pub(super) fn prepare(&self, profile: &Path, endpoint: SocketAddrV4) -> Result<()> {
        valid_endpoint(endpoint)?;
        self.prepare_pinned(self.load(profile)?, endpoint, || {})
    }
    fn prepare_pinned(
        &self,
        mut loaded: Profile,
        endpoint: SocketAddrV4,
        before_replace: impl FnOnce(),
    ) -> Result<()> {
        valid_endpoint(endpoint)?;
        ensure!(
            endpoint.port() == loaded.record.peer.port,
            "resolved peer port changed"
        );
        self.root_bound(&loaded.root)?;
        loaded.bound()?;
        if loaded.config.peer == SocketAddr::V4(endpoint) {
            return Ok(());
        }
        loaded.config.peer = SocketAddr::V4(endpoint);
        let temp = format!(".agent-{}.tmp", agent_config::random_id()?);
        // A power loss may leave the private staging file in the store root.
        // It cannot make the committed profile look incomplete on the next login.
        let cleanup = Arc::clone(&loaded.root);
        let result = (|| {
            loaded
                .root
                .create_private(&temp, &serde_json::to_vec_pretty(&loaded.config)?)?;
            loaded.directory.read_private("agent.json", 65536)?;
            before_replace();
            loaded
                .root
                .replace_file(&temp, &loaded.directory, "agent.json")?;
            loaded.directory.sync()?;
            // If a public name was replaced, report failure rather than activate that path.
            // The replacement above still operated only on the original validated directory.
            self.root_bound(&loaded.root)?;
            loaded.bound()?;
            let reloaded =
                self.load_pinned(loaded.path, loaded.name, loaded.root, loaded.directory)?;
            self.root_bound(&reloaded.root)?;
            reloaded.bound()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = cleanup.unlink_file(&temp);
        }
        result
    }
    pub(super) fn forget(&self, profile: &Path) -> Result<()> {
        self.forget_pinned(self.load(profile)?)
    }
    fn forget_pinned(&self, loaded: Profile) -> Result<()> {
        loaded.lock_session()?;
        let tombstone = format!(".forgotten-{}", agent_config::random_id()?);
        loaded.root.rename_new(&loaded.name, &tombstone)?;
        // Rename does not follow a substituted source symlink. Authenticate the actual
        // renamed directory against the already validated descriptor BEFORE deleting any leaf.
        // Failure deliberately leaves the unverified tombstone untouched.
        loaded
            .root
            .same_child(OsStr::new(&tombstone), &loaded.directory)?;
        for optional in [STAGED_TRANSFER, PENDING_TRANSFER] {
            if loaded.directory.has_child(optional)? {
                loaded.directory.unlink_file(optional)?;
            }
        }
        for name in FILES {
            loaded.directory.unlink_file(name)?;
        }
        loaded
            .root
            .unlink_directory(&tombstone, &loaded.directory)?;
        loaded.root.sync()?;
        Ok(())
    }
}

pub(super) struct Stage {
    root: Arc<Directory>,
    directory: Directory,
    staging_name: String,
    final_name: String,
    final_path: PathBuf,
    published: bool,
}
impl Stage {
    pub(super) fn publish(&mut self) -> Result<PathBuf> {
        self.directory.private()?;
        self.root.rename_new(&self.staging_name, &self.final_name)?;
        self.root
            .same_child(OsStr::new(&self.final_name), &self.directory)?;
        self.published = true;
        self.root.sync()?;
        Ok(self.final_path.clone())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.published {
            // Even a moved/replaced staging name cannot redirect this fixed-leaf cleanup.
            for name in FILES {
                let _ = self.directory.unlink_file(name);
            }
            let _ = self
                .root
                .unlink_directory(&self.staging_name, &self.directory);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::fs::symlink;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = fs::canonicalize(std::env::temp_dir())
                .unwrap()
                .join(format!(
                    "sloppymouse-pairing-stage-{}",
                    agent_config::random_id().unwrap()
                ));
            fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn local() -> Local {
        let binding: Config = serde_json::from_value(json!({
            "version":1,"group":"desk","local_host":"first",
            "keyboard":{"logical_id":"keyboard","selector":{"vendor_id":13364,"product_id":3089,"transport":"bluetooth","usage_page":1,"usage":6,"serial":"fixture-keyboard"}},
            "mouse":{"logical_id":"mouse","selector":{"vendor_id":1133,"product_id":45108,"transport":"bluetooth","usage_page":1,"usage":2,"serial":"fixture-mouse"},"device_index":255,"report_id":17,"expected_unit_id":"12345678"},
            "destinations":{}})).unwrap();
        Local {
            binding,
            metadata: Metadata {
                version: 1,
                host: "first".into(),
                group: "desk".into(),
                keyboard: "keyboard".into(),
                mouse: "mouse".into(),
                unit: "12345678".into(),
                channel: 1,
                port: 24873,
                service: "11111111111111111111111111111111".into(),
            },
        }
    }
    fn peer(local: &Local) -> Metadata {
        let mut peer = local.metadata.clone();
        peer.host = "second".into();
        peer.channel = 2;
        peer.service = "22222222222222222222222222222222".into();
        peer
    }
    #[test]
    fn abandoned_stage_is_private_and_removed_without_publishing_trust() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let local = local();
        let stage = store
            .stage(
                &local,
                &peer(&local),
                Ipv4Addr::LOCALHOST,
                "0123456789abcdef0123456789abcdef",
                &[9; 32],
            )
            .unwrap();
        let pending = store.root.join(&stage.staging_name);
        private_directory(&pending).unwrap();
        assert_eq!(
            read_private(&pending.join("pair.key"), 32).unwrap(),
            [9; 32]
        );
        assert!(!stage.final_path.exists());
        drop(stage);
        assert!(!pending.exists());
        assert_eq!(fs::read_dir(&store.root).unwrap().count(), 0);
    }
    #[test]
    fn publication_is_exclusive_and_reusable_without_changing_a_previous_profile() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let local = local();
        let peer = peer(&local);
        let pair_id = "0123456789abcdef0123456789abcdef";
        let mut stage = store
            .stage(&local, &peer, Ipv4Addr::LOCALHOST, pair_id, &[9; 32])
            .unwrap();
        let profile = stage.publish().unwrap();
        drop(stage);
        let first = fs::read(profile.join("agent.json")).unwrap();
        assert!(store.load(&profile).is_ok());
        assert!(
            store
                .stage(&local, &peer, Ipv4Addr::LOCALHOST, pair_id, &[10; 32])
                .is_err()
        );
        assert_eq!(fs::read(profile.join("agent.json")).unwrap(), first);
        assert_eq!(
            read_private(&profile.join("pair.key"), 32).unwrap(),
            [9; 32]
        );
        let second_id = "abcdef0123456789abcdef0123456789";
        let mut second = store
            .stage(&local, &peer, Ipv4Addr::LOCALHOST, second_id, &[10; 32])
            .unwrap();
        let second = second.publish().unwrap();
        store.forget(&profile).unwrap();
        assert!(store.load(&second).is_ok());
        assert_eq!(
            read_private(&second.join("pair.key"), 32).unwrap(),
            [10; 32]
        );
    }
    #[test]
    fn concurrent_target_creation_is_never_replaced_by_publication() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let local = local();
        let mut stage = store
            .stage(
                &local,
                &peer(&local),
                Ipv4Addr::LOCALHOST,
                "0123456789abcdef0123456789abcdef",
                &[9; 32],
            )
            .unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&stage.final_path)
            .unwrap();
        let marker = stage.final_path.join("do-not-replace");
        fs::write(&marker, b"existing data").unwrap();
        assert!(stage.publish().is_err());
        drop(stage);
        assert_eq!(fs::read(marker).unwrap(), b"existing data");
    }
    fn private_directory(path: &Path) -> Result<()> {
        walk_root(path, false)?
            .context("missing private directory")?
            .private()
    }
    fn read_private(path: &Path, limit: u64) -> Result<Vec<u8>> {
        let parent = walk_root(path.parent().context("missing parent")?, false)?
            .context("missing parent")?;
        parent.read_private(
            path.file_name()
                .and_then(|v| v.to_str())
                .context("invalid child")?,
            limit,
        )
    }
    fn published(store: &Store) -> PathBuf {
        let local = local();
        store
            .stage(
                &local,
                &peer(&local),
                Ipv4Addr::LOCALHOST,
                "0123456789abcdef0123456789abcdef",
                &[9; 32],
            )
            .unwrap()
            .publish()
            .unwrap()
    }
    #[test]
    fn saved_session_redials_changed_address_and_retains_exact_transfer_across_restart() {
        use crate::agent::SavedSession;
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let profile = published(&store);
        let config = profile.join("agent.json");
        let session = ManagedSession::open(&config).unwrap();
        let initial = session.peer_address().unwrap();
        let address = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 42), initial.port());
        assert!(ManagedSession::open(&config).is_err());
        assert!(store.forget(&profile).is_err());
        let request = crate::follow::Request {
            id: format!("{}:1", "a".repeat(32)),
            group: "desk".into(),
            destination: "second".into(),
            epoch: 1,
            arrival: 1,
            activity: 0,
        };
        session.record(&request).unwrap();
        assert!(session.record(&request).is_err());
        store.prepare(&profile, address).unwrap();
        assert_eq!(session.peer_address().unwrap(), SocketAddr::V4(address));
        let mut changed = session.0.config.clone();
        changed.peer_host = "another-mac".into();
        assert!(session.0.config.refreshed_peer(changed).is_err());
        drop(session);
        // Simulate an interrupted preparation in the store and an incomplete
        // journal stage. Neither is a committed address or write authorization.
        fs::write(store.root.join(".agent-abandoned.tmp"), b"{").unwrap();
        fs::write(profile.join(STAGED_TRANSFER), b"{").unwrap();
        let resumed = ManagedSession::open(&config).unwrap();
        assert!(!profile.join(STAGED_TRANSFER).exists());
        assert_eq!(resumed.pending().unwrap().unwrap().id, request.id);
        assert!(resumed.clear("unrelated").is_err());
        resumed.clear(&request.id).unwrap();
        assert!(resumed.pending().unwrap().is_none());
        drop(resumed);
        store.forget(&profile).unwrap();
    }

    fn outside(temp: &Temp) -> PathBuf {
        let outside = temp.0.join("outside");
        fs::DirBuilder::new().mode(0o700).create(&outside).unwrap();
        for name in FILES {
            fs::write(outside.join(name), format!("outside {name}")).unwrap();
        }
        outside
    }
    fn outside_unchanged(outside: &Path) {
        for name in FILES {
            assert_eq!(
                fs::read(outside.join(name)).unwrap(),
                format!("outside {name}").as_bytes()
            );
        }
        assert_eq!(fs::read_dir(outside).unwrap().count(), FILES.len());
    }
    #[test]
    fn forget_rejects_a_substituted_profile_after_validation_without_following_it() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let profile = published(&store);
        let loaded = store.load(&profile).unwrap();
        let original = temp.0.join("original-profile");
        let outside = outside(&temp);
        fs::rename(&profile, &original).unwrap();
        symlink(&outside, &profile).unwrap();
        assert_eq!(
            loaded.directory.read_private("pair.key", 32).unwrap(),
            [9; 32]
        );
        // The rename sees the substituted symlink; post-rename identity admission
        // rejects it before any fixed leaf is unlinked through the validated descriptor.
        assert!(store.forget_pinned(loaded).is_err());
        outside_unchanged(&outside);
        for name in FILES {
            assert!(original.join(name).is_file());
        }
    }
    #[test]
    fn forget_rejects_a_different_real_directory_after_rename_by_inode_identity() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let profile = published(&store);
        let loaded = store.load(&profile).unwrap();
        let outside = outside(&temp);
        fs::rename(&profile, temp.0.join("original-profile")).unwrap();
        // A real directory also needs an identity match; O_NOFOLLOW alone is not enough.
        fs::rename(&outside, &profile).unwrap();
        assert!(store.forget_pinned(loaded).is_err());
        let tombstone = fs::read_dir(&store.root)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".forgotten-")
            })
            .unwrap();
        outside_unchanged(&tombstone);
    }
    #[test]
    fn prepare_rejects_replaced_profile_after_acquisition_and_does_not_touch_outside() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let profile = published(&store);
        let loaded = store.load(&profile).unwrap();
        let original = temp.0.join("original-profile");
        let outside = outside(&temp);
        let config = fs::read(profile.join("agent.json")).unwrap();
        fs::rename(&profile, &original).unwrap();
        symlink(&outside, &profile).unwrap();
        assert!(
            store
                .prepare_pinned(loaded, "192.0.2.1:24873".parse().unwrap(), || {})
                .is_err()
        );
        outside_unchanged(&outside);
        assert_eq!(fs::read(original.join("agent.json")).unwrap(), config);
    }
    #[test]
    fn prepare_replacement_between_validation_and_commit_stays_on_original_descriptor() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let profile = published(&store);
        let loaded = store.load(&profile).unwrap();
        let original = temp.0.join("original-profile");
        let outside = outside(&temp);
        let result = store.prepare_pinned(loaded, "192.0.2.1:24873".parse().unwrap(), || {
            fs::rename(&profile, &original).unwrap();
            symlink(&outside, &profile).unwrap();
        });
        assert!(result.is_err());
        outside_unchanged(&outside);
        assert_eq!(fs::read_dir(&original).unwrap().count(), FILES.len());
        let config: serde_json::Value =
            serde_json::from_slice(&fs::read(original.join("agent.json")).unwrap()).unwrap();
        assert_eq!(config["peer"], "192.0.2.1:24873");
    }
    #[test]
    fn replaced_root_cannot_redirect_reads_writes_or_forget_after_handle_acquisition() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let profile = published(&store);
        let loaded = store.load(&profile).unwrap();
        let original_root = temp.0.join("original-root");
        let outside = outside(&temp);
        fs::rename(&store.root, &original_root).unwrap();
        symlink(&outside, &store.root).unwrap();
        // An already acquired descriptor still reads only the original validated key.
        assert_eq!(
            loaded.directory.read_private("pair.key", 32).unwrap(),
            [9; 32]
        );
        assert!(store.load(&profile).is_err());
        assert!(
            store
                .prepare(&profile, "192.0.2.1:24873".parse().unwrap())
                .is_err()
        );
        // The retained profile may be removed, but only in its originally pinned root.
        assert!(store.forget_pinned(loaded).is_ok());
        outside_unchanged(&outside);
        assert!(
            !original_root
                .join("0123456789abcdef0123456789abcdef")
                .exists()
        );
    }
    #[test]
    fn staged_cleanup_does_not_follow_a_replaced_staging_name() {
        let temp = Temp::new();
        let store = Store::new(&temp.0.join("pairs")).unwrap();
        let local = local();
        let stage = store
            .stage(
                &local,
                &peer(&local),
                Ipv4Addr::LOCALHOST,
                "0123456789abcdef0123456789abcdef",
                &[9; 32],
            )
            .unwrap();
        let pending = store.root.join(&stage.staging_name);
        let original = temp.0.join("original-stage");
        let outside = outside(&temp);
        fs::rename(&pending, &original).unwrap();
        symlink(&outside, &pending).unwrap();
        drop(stage);
        outside_unchanged(&outside);
        assert_eq!(fs::read_dir(&original).unwrap().count(), 0);
    }
}
