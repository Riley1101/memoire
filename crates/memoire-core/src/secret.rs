//! Secrets in the OS keyring: the GitHub token, the Dropbox refresh token,
//! and the OpenRouter key, which `memoire-ai` keeps here.

use keyring::{Entry, Error};
use std::sync::{Mutex, MutexGuard, PoisonError};

pub type SecretError = Error;

const SERVICE: &str = "memoire";

enum Cached {
    Unread,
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

    fn entry(&self) -> Result<Entry, Error> {
        Entry::new(SERVICE, self.user)
    }

    fn cache(&self) -> MutexGuard<'_, Cached> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn load(&self) -> Result<Option<String>, Error> {
        let mut cache = self.cache();
        if let Cached::Read(value) = &*cache {
            return Ok(value.clone());
        }
        let value = match self.entry()?.get_password() {
            Ok(value) => Some(value),
            Err(Error::NoEntry) => None,
            Err(error) => return Err(error),
        };
        *cache = Cached::Read(value.clone());
        Ok(value)
    }

    pub fn save(&self, value: &str) -> Result<(), Error> {
        self.entry()?.set_password(value)?;
        *self.cache() = Cached::Read(Some(value.to_string()));
        Ok(())
    }

    pub fn clear(&self) -> Result<(), Error> {
        *self.cache() = Cached::Read(None);
        match self.entry()?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(error),
        }
    }
}
