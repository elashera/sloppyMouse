//! New-only binding persistence, pinned from '/' to private leaf descriptors.
use super::*;
use crate::config::Config;
use std::{
    ffi::{CString, OsStr},
    fs::File,
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, PermissionsExt},
        },
    },
    path::PathBuf,
};
const FLAGS: i32 = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

struct Directory(File);
fn file(fd: i32) -> Result<File> {
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
impl Directory {
    fn open(&self, name: &OsStr) -> Result<Self> {
        let name = CString::new(name.as_bytes())?;
        Ok(Self(file(unsafe {
            libc::openat(self.0.as_raw_fd(), name.as_ptr(), FLAGS)
        })?))
    }
    fn create(&self, name: &OsStr) -> Result<Self> {
        let encoded = CString::new(name.as_bytes())?;
        ensure!(
            unsafe { libc::mkdirat(self.0.as_raw_fd(), encoded.as_ptr(), 0o700) } == 0,
            "create private directory failed"
        );
        let directory = self.open(name)?;
        directory.validate(true)?;
        Ok(directory)
    }
    fn validate(&self, private: bool) -> Result<()> {
        let meta = self.0.metadata()?;
        let mode = meta.permissions().mode();
        let uid = unsafe { libc::geteuid() };
        ensure!(
            meta.is_dir() && (meta.uid() == uid || meta.uid() == 0),
            "unsafe directory owner"
        );
        ensure!(
            mode & 0o022 == 0 || (meta.uid() == 0 && mode & 0o1000 != 0),
            "unsafe writable ancestor"
        );
        if private {
            ensure!(
                meta.uid() == uid && mode & 0o777 == 0o700,
                "managed directory must be private"
            );
        }
        Ok(())
    }
    fn identity(&self) -> Result<(u64, u64)> {
        let meta = self.0.metadata()?;
        Ok((meta.dev(), meta.ino()))
    }
}

pub(super) fn save_new(store: &Path, config: &Config) -> Result<PathBuf> {
    validate_store(store)?;
    config.validate()?;
    let bytes = serde_json::to_vec_pretty(config)?;
    ensure!(bytes.len() < 65536, "binding too large");
    let root = CString::new("/")?;
    let mut chain = vec![Directory(file(unsafe {
        libc::open(root.as_ptr(), FLAGS)
    })?)];
    let mut names = Vec::new();
    chain[0].validate(false)?;
    for component in store.components() {
        let Component::Normal(name) = component else {
            continue;
        };
        let parent = chain.last().context("missing root descriptor")?;
        let next = match parent.open(name) {
            Ok(directory) => directory,
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                parent.create(name)?
            }
            Err(error) => return Err(error),
        };
        next.validate(false)?;
        chain.push(next);
        names.push(name.to_owned());
    }
    let parent = chain.last().context("missing setup store")?;
    parent.validate(true)?;
    let name = super::random_id()?;
    let leaf = parent.create(OsStr::new(&name))?;
    names.push(name.clone().into());
    chain.push(leaf);
    validate_chain(&chain, &names)?;
    let directory = chain.last().context("missing binding directory")?;
    let mut binding = file(unsafe {
        libc::openat(
            directory.0.as_raw_fd(),
            c"binding.json".as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    })?;
    let meta = binding.metadata()?;
    ensure!(
        meta.is_file()
            && meta.nlink() == 1
            && meta.uid() == unsafe { libc::geteuid() }
            && meta.permissions().mode() & 0o777 == 0o600,
        "unsafe new binding"
    );
    binding.write_all(&bytes)?;
    binding.write_all(b"\n")?;
    binding.sync_all()?;
    directory.0.sync_all()?;
    chain[chain.len() - 2].0.sync_all()?;
    // No pathname is reopened for a write or deletion; replacement fails publication.
    validate_chain(&chain, &names)?;
    Ok(store.join(name).join("binding.json"))
}
fn validate_chain(chain: &[Directory], names: &[std::ffi::OsString]) -> Result<()> {
    for (index, name) in names.iter().enumerate() {
        let current = chain[index].open(name)?;
        current.validate(index + 3 >= chain.len())?;
        ensure!(
            current.identity()? == chain[index + 1].identity()?,
            "managed ancestor changed"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, symlink},
    };

    #[test]
    fn private_new_bindings_preserve_previous_files_and_reject_symlinks() {
        let root = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "sloppymouse-setup-store-{}",
                super::super::random_id().unwrap()
            ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let store = root.join("setup");
        let config: Config = serde_json::from_value(json!({"version":1,"group":"escritorio","local_host":"random-local-host",
            "keyboard":{"logical_id":"mi-keychron","selector":{"vendor_id":13364,"product_id":1,"transport":"bluetooth","usage_page":1,"usage":6,"path":"fixture-keyboard"}},
            "mouse":{"logical_id":"mi-mx-master","selector":{"vendor_id":1133,"product_id":1,"transport":"bluetooth","usage_page":1,"usage":2,"path":"fixture-mouse"},"device_index":255,"report_id":17,"expected_unit_id":"12345678"},"destinations":{}})).unwrap();
        let first = save_new(&store, &config).unwrap();
        let previous = fs::read(&first).unwrap();
        let second = save_new(&store, &config).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), previous);
        assert_eq!(
            fs::metadata(&store).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(first.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&first).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let alias = root.join("alias");
        symlink(&store, &alias).unwrap();
        assert!(save_new(&alias, &config).is_err());
        assert_eq!(fs::read_dir(&store).unwrap().count(), 2);
        fs::set_permissions(&store, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(save_new(&store, &config).is_err());
        assert_eq!(fs::read(&first).unwrap(), previous);
        // This fixture owns exactly these new paths; production setup performs no deletion.
        fs::remove_file(alias).unwrap();
        for binding in [first, second] {
            fs::remove_file(&binding).unwrap();
            fs::remove_dir(binding.parent().unwrap()).unwrap();
        }
        fs::remove_dir(store).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
