//! The account's sign-in in the macOS Keychain (`packs-in-the-apps.md`
//! §4): one generic password, service `learning-skills-app.account`,
//! account `sign-in`, holding `account_client::Saved` as JSON. Only on
//! this Mac (never synced to iCloud).
//!
//! Tests never touch it: `store()` is memory there.

// In tests `store()` never makes a `Keychain`, so its parts go unused.
#![cfg_attr(test, allow(dead_code))]

use learning_skills_engine::account::TokenStore;
use std::sync::Arc;

pub const SERVICE: &str = "learning-skills-app.account";
/// A throwaway run's own entry, so it never reads or writes the owner's.
pub const SANDBOX_SERVICE: &str = "learning-skills-app.account.sandbox";

/// The Keychain service this run uses.
pub fn service() -> &'static str {
    if crate::sandbox::on() { SANDBOX_SERVICE } else { SERVICE }
}
const ACCOUNT: &str = "sign-in";

/// Where the sign-in is kept: the Keychain in the app, memory in tests.
pub fn store() -> Arc<dyn TokenStore> {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        Arc::new(Keychain)
    }
    #[cfg(any(not(target_os = "macos"), test))]
    {
        Arc::new(crate::account_client::MemoryTokens::default())
    }
}

#[cfg(target_os = "macos")]
pub struct Keychain;

#[cfg(target_os = "macos")]
mod mac {
    use super::{ACCOUNT, Keychain};
    use learning_skills_engine::account::TokenStore;
    use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType};
    use objc2_security::{
        SecItemAdd, SecItemCopyMatching, SecItemDelete, errSecItemNotFound, errSecSuccess, kSecAttrAccessible,
        kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, kSecAttrAccount, kSecAttrService, kSecClass, kSecClassGenericPassword,
        kSecMatchLimit, kSecMatchLimitOne, kSecReturnData, kSecValueData,
    };

    /// The item's query, plus `extra` pairs.
    fn query(extra: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
        let service = CFString::from_str(super::service());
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

    impl TokenStore for Keychain {
        fn get(&self) -> Option<String> {
            // SAFETY: as in `query`.
            let (ret, yes, limit, one) = unsafe { (kSecReturnData, objc2_core_foundation::kCFBooleanTrue?, kSecMatchLimit, kSecMatchLimitOne) };
            let q = query(&[(ret, yes.as_ref()), (limit, one.as_ref())]);
            let mut out: *const CFType = std::ptr::null();
            // SAFETY: a valid query; `out` receives a +1 reference or
            // stays null.
            let status = unsafe { SecItemCopyMatching(q.as_opaque(), &mut out) };
            if status != errSecSuccess || out.is_null() {
                return None;
            }
            // SAFETY: SecItemCopyMatching returned a retained object.
            let item = unsafe { CFRetained::from_raw(std::ptr::NonNull::new(out.cast_mut())?) };
            let data = item.downcast::<CFData>().ok()?;
            String::from_utf8(data.to_vec()).ok()
        }

        fn set(&self, value: &str) -> Result<(), String> {
            self.clear()?;
            let data = CFData::from_bytes(value.as_bytes());
            // SAFETY: as in `query`.
            let (val, access, after) = unsafe { (kSecValueData, kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly) };
            let attrs = query(&[(val, data.as_ref()), (access, after.as_ref())]);
            // SAFETY: valid attributes; no result asked for.
            match unsafe { SecItemAdd(attrs.as_opaque(), std::ptr::null_mut()) } {
                s if s == errSecSuccess => Ok(()),
                s => Err(format!("the Keychain said {s}")),
            }
        }

        fn clear(&self) -> Result<(), String> {
            let q = query(&[]);
            // SAFETY: a valid query.
            match unsafe { SecItemDelete(q.as_opaque()) } {
                s if s == errSecSuccess || s == errSecItemNotFound => Ok(()),
                s => Err(format!("the Keychain said {s}")),
            }
        }
    }
}
