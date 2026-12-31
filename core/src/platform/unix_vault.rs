//! Native Unix credential storage. Plain files are only read for a verified one-way migration.
use crate::{
    auth::{Failure, Login},
    store,
};
use keyring::{Entry, Error};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub struct Vault {
    entry: Result<Entry, Failure>,
    legacy: PathBuf,
    owner: Option<String>,
}

#[derive(Serialize)]
struct SecretRef<'a> {
    user: &'a str,
    password: &'a str,
}
#[derive(Deserialize)]
struct Secret {
    user: String,
    password: String,
}

impl Vault {
    pub fn new(dir: &Path) -> Self {
        Self::open(dir, None)
    }
    pub fn for_account(dir: &Path, id: &str) -> Self {
        Self::open(dir, Some(id))
    }
    fn open(dir: &Path, id: Option<&str>) -> Self {
        let name = id.unwrap_or("default");
        let valid =
            id.is_none() || (name.len() == 12 && name.bytes().all(|b| b.is_ascii_hexdigit()));
        let key = format!("{}/{}", super::short_hash(&dir.to_string_lossy()), name);
        // Never let an invalid preference reference another profile or an arbitrary path.
        let entry = if valid {
            system_entry(&key)
        } else {
            Err(Failure::CredentialStore)
        };
        Self {
            entry,
            legacy: dir.join(if valid {
                format!(".cred-{name}")
            } else {
                ".cred-invalid".into()
            }),
            owner: id.map(str::to_owned),
        }
    }

    fn entry(&self) -> Result<&Entry, Failure> {
        self.entry.as_ref().map_err(|_| Failure::CredentialStore)
    }

    fn check_owner(&self, user: &str) -> Result<(), Failure> {
        if self
            .owner
            .as_ref()
            .is_some_and(|id| *id != store::account_id(user))
        {
            return Err(Failure::MissingCredential);
        }
        Ok(())
    }

    fn decode(&self, bytes: &[u8]) -> Result<Login, Failure> {
        let s: Secret = serde_json::from_slice(bytes).map_err(|_| Failure::CredentialStore)?;
        let login = Login::new(s.user, s.password)?;
        self.check_owner(&login.user)?;
        Ok(login)
    }

    fn legacy_exists(&self) -> Result<bool, Failure> {
        match self.legacy.symlink_metadata() {
            Ok(m) if m.is_file() && m.len() <= 8192 => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            _ => Err(Failure::CredentialStore),
        }
    }

    fn remove_legacy(&self) -> Result<(), Failure> {
        if self.legacy_exists()? {
            fs::remove_file(&self.legacy).map_err(|_| Failure::CredentialStore)?;
        }
        Ok(())
    }

    pub fn save(&self, login: &Login) -> Result<(), Failure> {
        self.check_owner(&login.user)?;
        let entry = self.entry()?;
        let payload = Zeroizing::new(
            serde_json::to_vec(&SecretRef {
                user: &login.user,
                password: login.password.as_str(),
            })
            .map_err(|_| Failure::CredentialStore)?,
        );
        entry
            .set_secret(&payload)
            .map_err(|_| Failure::CredentialStore)?;
        if self.legacy_exists()? {
            // A rejected or incomplete migration must leave the legacy file intact.
            let check = Zeroizing::new(entry.get_secret().map_err(|_| Failure::CredentialStore)?);
            if check.as_slice() != payload.as_slice() {
                return Err(Failure::CredentialStore);
            }
            self.remove_legacy()?;
        }
        Ok(())
    }

    pub fn read(&self) -> Result<Login, Failure> {
        match self.entry()?.get_secret() {
            Ok(data) => {
                let login = self.decode(&Zeroizing::new(data))?;
                // A prior migration may have stopped between verification and cleanup.
                if self.legacy_exists()? {
                    let old = Zeroizing::new(
                        fs::read(&self.legacy).map_err(|_| Failure::CredentialStore)?,
                    );
                    let previous = self.decode(&old)?;
                    if previous.user != login.user || previous.password != login.password {
                        return Err(Failure::CredentialStore);
                    }
                    self.remove_legacy()?;
                }
                Ok(login)
            }
            Err(Error::NoEntry) => {
                if !self.legacy_exists()? {
                    return Err(Failure::MissingCredential);
                }
                let old =
                    Zeroizing::new(fs::read(&self.legacy).map_err(|_| Failure::CredentialStore)?);
                let login = self.decode(&old)?;
                self.save(&login)?;
                Ok(login)
            }
            Err(_) => Err(Failure::CredentialStore),
        }
    }

    pub fn migrate_if_needed(&self) -> Result<(), Failure> {
        if self.legacy_exists()? {
            self.read()?;
        }
        Ok(())
    }

    pub fn forget(&self) -> Result<(), Failure> {
        let entry = self.entry()?;
        // Do not let a stale file recreate an entry after the user forgets it.
        self.remove_legacy()?;
        match entry.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(_) => Err(Failure::CredentialStore),
        }
    }
}

#[cfg(not(test))]
fn system_entry(key: &str) -> Result<Entry, Failure> {
    Entry::new("cn.jluconnect.desktop.rust", key).map_err(|_| Failure::CredentialStore)
}

#[cfg(test)]
fn system_entry(_: &str) -> Result<Entry, Failure> {
    Ok(Entry::new_with_credential(Box::new(
        keyring::mock::MockCredential::default(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyring::mock::MockCredential;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let id = getrandom::u64().unwrap();
            let dir = std::env::temp_dir().join(format!("jlu-mock-vault-{id:016x}"));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn account(&self) -> Vault {
            Vault::for_account(&self.0, &store::account_id("demo"))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.account().legacy);
            let _ = fs::remove_file(Vault::new(&self.0).legacy);
            let _ = fs::remove_dir(&self.0);
        }
    }

    fn fail_next(vault: &Vault) {
        let mock = vault
            .entry()
            .unwrap()
            .get_credential()
            .downcast_ref::<MockCredential>()
            .unwrap();
        mock.set_error(Error::PlatformFailure(
            std::io::Error::other("locked").into(),
        ));
    }

    #[test]
    fn round_trip_and_forget_never_create_a_plain_file() {
        let f = Fixture::new();
        let v = f.account();
        let login = Login::new("demo".into(), "test-only".into()).unwrap();
        fail_next(&v);
        assert_eq!(v.save(&login), Err(Failure::CredentialStore));
        assert!(!v.legacy.exists());
        v.save(&login).unwrap();
        assert_eq!(v.read().unwrap().user, login.user);
        assert!(!v.legacy.exists());
        v.forget().unwrap();
        v.forget().unwrap();
        assert!(matches!(v.read(), Err(Failure::MissingCredential)));
    }

    #[test]
    fn legacy_file_is_removed_only_after_verified_migration() {
        let f = Fixture::new();
        for v in [f.account(), Vault::new(&f.0)] {
            fs::write(&v.legacy, br#"{"user":"demo","password":"test-only"}"#).unwrap();
            fail_next(&v);
            assert_eq!(v.migrate_if_needed(), Err(Failure::CredentialStore));
            assert!(v.legacy.exists());
            v.migrate_if_needed().unwrap();
            assert!(!v.legacy.exists());
            assert_eq!(v.read().unwrap().password.as_str(), "test-only");
            v.forget().unwrap();
        }
    }

    #[test]
    fn refuse_mismatched_profile_and_invalid_account_paths() {
        let f = Fixture::new();
        let v = f.account();
        fs::write(&v.legacy, br#"{"user":"other","password":"test-only"}"#).unwrap();
        assert!(matches!(v.read(), Err(Failure::MissingCredential)));
        assert!(v.legacy.exists());
        assert!(matches!(
            v.entry().unwrap().get_secret(),
            Err(Error::NoEntry)
        ));
        assert!(Vault::for_account(&f.0, "../bad").forget().is_err());
        v.forget().unwrap();
        assert!(!v.legacy.exists());
    }
}
