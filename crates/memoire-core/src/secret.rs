//! Secrets: the GitHub token, the Dropbox refresh token, and the OpenRouter
//! key, which `memoire-ai` keeps here.
//!
//! On Windows and Linux they are in the OS keyring. On macOS each is a file
//! only its owner can read, in `~/Library/Application Support/memoire/secrets`:
//! the app is signed ad hoc, so the keychain takes every build for a new app
//! and asks for the login password again. A secret an older version left in the
//! keychain is looked for once, and the answer, even a refusal, is written down
//! as a file (empty for none) so the keychain is never asked again.
//!
//! The files are encrypted with a key made from the Mac's hardware id, so a
//! copy in a backup or on another machine is no use. It doesn't stop a program
//! running as the same user, which can make the same key. A file that can't be
//! decrypted, as after moving to a new Mac, counts as no secret: sign in again.
//!
//! `is_saved` is asked on every frame, so after a failure it answers no for a
//! while rather than waiting on the store again.

use keyring::{Entry, Error};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub type SecretError = Error;

const SERVICE: &str = "memoire";

#[cfg(target_os = "macos")]
pub const PLACE: &str = "in an encrypted file on this Mac";
#[cfg(not(target_os = "macos"))]
pub const PLACE: &str = "in your system keychain";

const TRY_AGAIN_AFTER: Duration = Duration::from_secs(30);

enum Cached {
    Unread,
    Failed(Instant),
    Read(Option<String>),
}

pub struct Secret {
    user: &'static str,
    cache: Mutex<Cached>,
}

impl Secret {
    pub const fn new(user: &'static str) -> Self {
        Self {
            user,
            cache: Mutex::new(Cached::Unread),
        }
    }

    fn cache(&self) -> MutexGuard<'_, Cached> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn load(&self) -> Result<Option<String>, Error> {
        let mut cache = self.cache();
        if let Cached::Read(value) = &*cache {
            return Ok(value.clone());
        }
        let value = match store::load(self.user) {
            Ok(value) => value,
            Err(error) => {
                *cache = Cached::Failed(Instant::now());
                return Err(error);
            }
        };
        *cache = Cached::Read(value.clone());
        Ok(value)
    }

    pub fn is_saved(&self) -> bool {
        if let Cached::Failed(at) = &*self.cache()
            && at.elapsed() < TRY_AGAIN_AFTER
        {
            return false;
        }
        matches!(self.load(), Ok(Some(_)))
    }

    pub fn save(&self, value: &str) -> Result<(), Error> {
        let mut cache = self.cache();
        store::save(self.user, value)?;
        *cache = Cached::Read(Some(value.to_string()));
        Ok(())
    }

    pub fn clear(&self) -> Result<(), Error> {
        let mut cache = self.cache();
        *cache = Cached::Read(None);
        store::clear(self.user)
    }
}

fn from_keyring(user: &str) -> Result<Option<String>, Error> {
    match Entry::new(SERVICE, user)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(not(target_os = "macos"))]
mod store {
    use super::{Entry, Error, SERVICE};

    pub(super) use super::from_keyring as load;

    pub fn save(user: &str, value: &str) -> Result<(), Error> {
        Entry::new(SERVICE, user)?.set_password(value)
    }

    pub fn clear(user: &str) -> Result<(), Error> {
        match Entry::new(SERVICE, user)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(target_os = "macos")]
mod store {
    use super::{Error, SERVICE, from_keyring};
    use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
    use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::io::{self, ErrorKind, Write};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    pub fn load(user: &str) -> Result<Option<String>, Error> {
        load_in(&dir()?, &key().map_err(failure)?, user, || {
            from_keyring(user)
        })
    }

    pub fn save(user: &str, value: &str) -> Result<(), Error> {
        write(&dir()?, &key().map_err(failure)?, user, value).map_err(failure)
    }

    pub fn clear(user: &str) -> Result<(), Error> {
        write_file(&dir()?, user, &[]).map_err(failure)
    }

    fn dir() -> Result<PathBuf, Error> {
        dirs::data_dir()
            .map(|dir| dir.join(SERVICE).join("secrets"))
            .ok_or_else(|| failure(io::Error::other("no home folder")))
    }

    fn failure(error: io::Error) -> Error {
        Error::PlatformFailure(Box::new(error))
    }

    #[expect(unsafe_code, reason = "the hardware id comes from gethostuuid")]
    fn hardware_id() -> io::Result<[u8; 16]> {
        let mut id = [0; 16];
        let wait = libc::timespec {
            tv_sec: 5,
            tv_nsec: 0,
        };
        if unsafe { libc::gethostuuid(id.as_mut_ptr(), &raw const wait) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(id)
    }

    pub(super) fn key() -> io::Result<Key> {
        Ok(key_for(&hardware_id()?))
    }

    pub(super) fn key_for(hardware_id: &[u8; 16]) -> Key {
        let mut hash = Sha256::new();
        hash.update(b"memoire secrets v1");
        hash.update(hardware_id);
        Key::from(<[u8; 32]>::from(hash.finalize()))
    }

    fn encrypt(key: &Key, user: &str, value: &str) -> io::Result<Vec<u8>> {
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let payload = Payload {
            msg: value.as_bytes(),
            aad: user.as_bytes(),
        };
        let sealed = XChaCha20Poly1305::new(key)
            .encrypt(&nonce, payload)
            .map_err(|_| io::Error::other("couldn't encrypt the secret"))?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    fn decrypt(key: &Key, user: &str, file: &[u8]) -> Option<String> {
        let (nonce, msg) = file.split_first_chunk::<24>()?;
        let payload = Payload {
            msg,
            aad: user.as_bytes(),
        };
        let value = XChaCha20Poly1305::new(key)
            .decrypt(&XNonce::from(*nonce), payload)
            .ok()?;
        String::from_utf8(value).ok()
    }

    pub(super) fn load_in(
        dir: &Path,
        key: &Key,
        user: &str,
        older: impl FnOnce() -> Result<Option<String>, Error>,
    ) -> Result<Option<String>, Error> {
        match fs::read(dir.join(user)) {
            Ok(file) => Ok(decrypt(key, user, &file)),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let value = older().ok().flatten();
                match &value {
                    Some(value) => write(dir, key, user, value),
                    None => write_file(dir, user, &[]),
                }
                .map_err(failure)?;
                Ok(value)
            }
            Err(error) => Err(failure(error)),
        }
    }

    pub(super) fn write(dir: &Path, key: &Key, user: &str, value: &str) -> io::Result<()> {
        write_file(dir, user, &encrypt(key, user, value)?)
    }

    pub(super) fn write_file(dir: &Path, user: &str, contents: &[u8]) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let tmp = dir.join(format!(".{user}.{}.tmp", std::process::id()));
        let _ = fs::remove_file(&tmp);
        let written = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(contents)?;
            file.sync_all()?;
            fs::rename(&tmp, dir.join(user))
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::Error;
    use super::store::{key, key_for, load_in, write, write_file};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_saved_secret_is_read_without_the_keychain_and_only_by_its_owner() {
        let key = key().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("secrets");
        write(&dir, &key, "key", "first").unwrap();
        write(&dir, &key, "key", "second").unwrap();
        let value = load_in(&dir, &key, "key", || panic!("asked the keychain")).unwrap();
        assert_eq!(value.as_deref(), Some("second"));
        let mode = |path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(dir.join("key")), 0o600);
        assert_eq!(mode(dir), 0o700);
    }

    #[test]
    fn an_older_secret_is_brought_over_once() {
        let key = key().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let value = load_in(dir.path(), &key, "key", || Ok(Some("old".into()))).unwrap();
        assert_eq!(value.as_deref(), Some("old"));
        let value = load_in(dir.path(), &key, "key", || panic!("asked again")).unwrap();
        assert_eq!(value.as_deref(), Some("old"));
    }

    #[test]
    fn a_refusal_is_not_asked_again_and_a_cleared_secret_stays_gone() {
        let key = key().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let refused = load_in(dir.path(), &key, "key", || Err(Error::NoEntry)).unwrap();
        assert_eq!(refused, None);
        write_file(dir.path(), "key", &[]).unwrap();
        let value = load_in(dir.path(), &key, "key", || panic!("asked again")).unwrap();
        assert_eq!(value, None);
    }

    #[test]
    fn a_file_is_unreadable_as_text_on_another_mac_or_under_another_name() {
        let key = key().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        write(dir, &key, "key", "sk-or-private").unwrap();
        let file = std::fs::read(dir.join("key")).unwrap();
        assert!(!file.windows(5).any(|part| part == b"sk-or"));

        let refuse = || panic!("asked the keychain");
        let other_mac = key_for(&[7; 16]);
        assert_eq!(load_in(dir, &other_mac, "key", refuse).unwrap(), None);
        write_file(dir, "renamed", &file).unwrap();
        assert_eq!(load_in(dir, &key, "renamed", refuse).unwrap(), None);

        let mut damaged = file;
        *damaged.last_mut().unwrap() ^= 1;
        write_file(dir, "key", &damaged).unwrap();
        assert_eq!(load_in(dir, &key, "key", refuse).unwrap(), None);
    }

    #[test]
    fn the_hardware_id_makes_the_same_key_each_time() {
        assert_eq!(key().unwrap(), key().unwrap());
        assert_ne!(key().unwrap(), key_for(&[0; 16]));
    }
}
