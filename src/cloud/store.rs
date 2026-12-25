//! The connected accounts. Windows encrypts them for the current user of this computer.

use super::{rclone, Api, Client, Cloud};
use crate::{app, util};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::*;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Account {
    pub cloud: Cloud,
    /// A new number for each sign-in.
    pub id: u64,
    /// The address or the name of the user, for the settings.
    pub name: String,
    /// The key for new access tokens, or the app password of Nextcloud.
    pub token: String,
    /// The id and the second key of the app that made the token.
    pub app: String,
    pub secret: String,
    /// The address and the name of the user on an own server.
    pub server: String,
    pub user: String,
    /// The cloud does not accept the token any more.
    pub lost: bool,
}
impl Account {
    pub fn new(cloud: Cloud) -> Account {
        let e = String::new;
        Account { cloud, id: util::random(), name: e(), token: e(), app: e(), secret: e(), server: e(), user: e(), lost: false }
    }
    pub(super) fn api(&self) -> &'static dyn Api {
        if self.app == rclone::APP { &rclone::Rclone } else { self.cloud.api() }
    }
}

static ALL: Mutex<Option<Vec<Account>>> = Mutex::new(None);

fn file() -> PathBuf {
    app::data_dir().join("cloud.dat")
}

fn with<T>(f: impl FnOnce(&mut Vec<Account>) -> T) -> T {
    let mut all = ALL.lock().unwrap();
    f(all.get_or_insert_with(|| {
        let b = std::fs::read(file()).ok().and_then(|b| crypt(&b, false));
        b.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }))
}
fn save(v: &[Account]) {
    if v.is_empty() {
        let _ = std::fs::remove_file(file());
        return;
    }
    let b = serde_json::to_vec(v).ok().and_then(|b| crypt(&b, true));
    let r = b.ok_or("no encryption".to_string()).and_then(|b| util::write_file(&file(), &b));
    if let Err(m) = r {
        crate::log!("cloud accounts: {m}");
    }
}

/// All accounts, in the order in which the settings show them.
pub fn accounts() -> Vec<Account> {
    with(|v| super::ALL.iter().filter_map(|c| v.iter().find(|a| a.cloud == *c).cloned()).collect())
}
/// Adds an account. A cloud has only one account.
pub fn add(a: Account) {
    with(|v| {
        v.retain(|x| x.cloud != a.cloud);
        v.push(a);
        save(v);
    });
}
/// The current token of a sign-in. It can be newer than the one in a copy of the account.
pub fn token(a: &Account) -> String {
    with(|v| v.iter().find(|x| x.id == a.id).map_or(a.token.clone(), |x| x.token.clone()))
}
pub fn new_token(id: u64, token: &str) {
    with(|v| {
        if let Some(a) = v.iter_mut().find(|a| a.id == id && a.token != token) {
            a.token = token.into();
            save(v);
        }
    });
}
/// Notes that the user must sign in again.
pub fn lost(id: u64) {
    with(|v| {
        if let Some(a) = v.iter_mut().find(|a| a.id == id && !a.lost) {
            a.lost = true;
            save(v);
        }
    });
}
/// Forgets an account and tells the cloud that the sign-in is not valid any more.
pub fn disconnect(cloud: Cloud) {
    super::stop_all(cloud);
    let old = with(|v| {
        let old = v.iter().position(|a| a.cloud == cloud).map(|i| v.remove(i));
        save(v);
        old
    });
    if let Some(acc) = old {
        std::thread::spawn(move || acc.api().leave(&Client { acc, job: None }));
    }
}

/// Encrypts or decrypts data with the key of the Windows user.
fn crypt(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as _ };
    let mut to = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let r = if lock {
            CryptProtectData(&from, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)
        } else {
            CryptUnprotectData(&from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut to)
        };
        r.inspect_err(|e| crate::log!("cloud accounts: {e}")).ok()?;
        let v = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData as _)));
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_encrypted() {
        let a = Account { token: "secret-token".into(), ..Account::new(Cloud::Google) };
        let b = serde_json::to_vec(std::slice::from_ref(&a)).unwrap();
        let locked = crypt(&b, true).unwrap();
        assert!(!locked.windows(12).any(|w| w == b"secret-token"));
        assert_eq!(serde_json::from_slice::<Vec<Account>>(&crypt(&locked, false).unwrap()).unwrap(), [a]);
        assert_eq!(crypt(&b, false), None);
    }
}
