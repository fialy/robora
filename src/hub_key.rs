//! The Mac's hub key in the macOS Keychain (hub-tls.md §1 and step 4): one
//! generic password, service `learning-skills-app.hub-key`, account
//! `hub-key`, holding the key's PKCS#8 DER, in his login keychain (owner,
//! 2026-12-22): never in iCloud Keychain, never in `library.db`, never
//! logged. The login keychain is in Time Machine backups, encrypted with
//! his login password. The this-Mac-only keychain (the data-protection
//! keychain) needs an Apple Developer account's signing; the key moves
//! there once the app has one (QUEUE, Later).
//!
//! The key is the Mac's identity to every paired device, so anything but
//! "no such item" is an error, and the hub then starts without TLS
//! rather than making a new key (`HubKey::load_or_create_in`).
//!
//! Tests and throwaway runs never use it: they keep a key file in their
//! own folder (`phone::tls_options`).

// In tests nothing makes a `Keychain`.
#![cfg_attr(test, allow(dead_code))]

pub const SERVICE: &str = "learning-skills-app.hub-key";
const ACCOUNT: &str = "hub-key";

/// A Keychain status in words for the Sync card: the ones a person can
/// act on, else the number.
pub fn keychain_words(status: i32) -> String {
    match status {
        // errSecUserCanceled
        -128 => "you chose not to allow it when macOS asked".into(),
        // errSecInteractionNotAllowed
        -25308 => "the Keychain is locked".into(),
        // errSecAuthFailed
        -25293 => "the Keychain password wasn\u{2019}t accepted".into(),
        n => format!("the Keychain answered {}", if n < 0 { format!("\u{2212}{}", n.unsigned_abs()) } else { n.to_string() }),
    }
}

#[cfg(target_os = "macos")]
pub struct Keychain;

#[cfg(target_os = "macos")]
mod mac {
    use super::{ACCOUNT, Keychain, SERVICE};
    use learning_skills_net::KeyStore;
    use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType};
    use objc2_security::{
        SecItemAdd, SecItemCopyMatching, errSecDuplicateItem, errSecItemNotFound, errSecSuccess, kSecAttrAccessible,
        kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, kSecAttrAccount, kSecAttrService, kSecClass, kSecClassGenericPassword,
        kSecMatchLimit, kSecMatchLimitOne, kSecReturnData, kSecValueData,
    };
    use std::io::{Error, ErrorKind};

    /// The item's query, plus `extra` pairs.
    fn query(extra: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
        let service = CFString::from_str(SERVICE);
        let account = CFString::from_str(ACCOUNT);
        // SAFETY: Security's constants are valid CFStrings for the
        // process's life.
        let (class, generic, svc, acct) = unsafe { (kSecClass, kSecClassGenericPassword, kSecAttrService, kSecAttrAccount) };
        let mut keys: Vec<&CFString> = vec![class, svc, acct];
        let mut values: Vec<&CFType> = vec![generic.as_ref(), service.as_ref(), account.as_ref()];
        for (k, v) in extra {
            keys.push(k);
            values.push(v);
        }
        CFDictionary::from_slices(&keys, &values)
    }

    impl KeyStore for Keychain {
        fn get(&self) -> std::io::Result<Option<Vec<u8>>> {
            // SAFETY: as in `query`.
            let (ret, limit, one) = unsafe { (kSecReturnData, kSecMatchLimit, kSecMatchLimitOne) };
            // SAFETY: a constant CFBoolean.
            let yes = unsafe { objc2_core_foundation::kCFBooleanTrue }.ok_or_else(|| Error::other("no CFBoolean"))?;
            let q = query(&[(ret, yes.as_ref()), (limit, one.as_ref())]);
            let mut out: *const CFType = std::ptr::null();
            // SAFETY: a valid query; `out` receives a +1 reference or
            // stays null.
            let status = unsafe { SecItemCopyMatching(q.as_opaque(), &mut out) };
            if status == errSecItemNotFound {
                return Ok(None);
            }
            if status != errSecSuccess || out.is_null() {
                // A refused prompt, a locked Keychain: not "no key".
                return Err(Error::other(super::keychain_words(status)));
            }
            // SAFETY: SecItemCopyMatching returned a retained object.
            let item = unsafe { CFRetained::from_raw(std::ptr::NonNull::new(out.cast_mut()).ok_or_else(|| Error::other("no item"))?) };
            let data = item.downcast::<CFData>().map_err(|_| Error::new(ErrorKind::InvalidData, "the Keychain item isn't data"))?;
            Ok(Some(data.to_vec()))
        }

        fn put(&self, der: &[u8]) -> std::io::Result<()> {
            let data = CFData::from_bytes(der);
            // SAFETY: as in `query`.
            let (val, access, after) = unsafe { (kSecValueData, kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly) };
            let attrs = query(&[(val, data.as_ref()), (access, after.as_ref())]);
            // SAFETY: valid attributes; no result asked for. Never an
            // update: an item that's there is the Mac's identity.
            match unsafe { SecItemAdd(attrs.as_opaque(), std::ptr::null_mut()) } {
                s if s == errSecSuccess => Ok(()),
                s if s == errSecDuplicateItem => Err(Error::from(ErrorKind::AlreadyExists)),
                s => Err(Error::other(super::keychain_words(s))),
            }
        }
    }
}
