//! Keeps the camera account for the next start. Windows encrypts it for the current user, so a
//! copied file cannot be opened with another Windows account or on another computer.
use super::*;
use std::ptr;
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
const NAME: &str = "hesap.dat";
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Account {
    pub user: String,
    pub pass: String,
    /// The TP-Link password for the camera settings. Empty if it was not entered.
    #[serde(default)]
    pub cloud: String,
}
fn crypt(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().ok()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    let (none, quiet) = (ptr::null(), CRYPTPROTECT_UI_FORBIDDEN);
    // Windows allocates the result. It is copied and then released.
    unsafe {
        let ok = if lock {
            CryptProtectData(&input, none, none.cast(), none.cast(), none.cast(), quiet, &mut out)
        } else {
            let name = ptr::null_mut();
            CryptUnprotectData(&input, name, none.cast(), none.cast(), none.cast(), quiet, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(v)
    }
}
impl Account {
    fn seal(&self) -> Option<Vec<u8>> {
        crypt(&serde_json::to_vec(self).ok()?, true)
    }
    fn open(data: &[u8]) -> Option<Self> {
        serde_json::from_slice(&crypt(data, false)?).ok()
    }
    pub fn load() -> Option<Self> {
        Self::open(&std::fs::read(file(NAME)).ok()?)
    }
    pub fn save(&self) -> bool {
        self.seal()
            .is_some_and(|v| std::fs::write(file(NAME), v).is_ok())
    }
    pub fn forget() {
        let _ = std::fs::remove_file(file(NAME));
    }
}
#[test]
fn account_is_encrypted() {
    let a = Account {
        user: "kamera".into(),
        pass: "gizli şifre".into(),
        cloud: "bulut".into(),
    };
    let mut v = a.seal().unwrap();
    assert!(!v.windows(6).any(|w| w == b"kamera" || w == b"gizli "));
    assert!(Account::open(&v).unwrap() == a);
    let n = v.len() / 2;
    v[n] ^= 1;
    assert!(Account::open(&v).is_none());
}
