//! Every connection of the page's but those to the font hosts goes to a
//! proxy that isn't there: the last layer, under WebKit's own rules, which
//! leave a scripted click on a link to open a connection (its host's name
//! alone can carry words out). macOS 14 and later.

use crate::rules::FONTS;
use objc2::{ClassType as _, msg_send};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSArray;
use objc2_web_kit::WKWebsiteDataStore;
use std::ffi::{CStr, CString, c_char, c_void};

type Object = *mut AnyObject;

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(from: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// One of Network.framework's functions, by name: older systems don't
/// have these, and the app must start there too.
fn function(name: &CStr) -> Option<*mut c_void> {
    const NOW: i32 = 2;
    // SAFETY: a system library, loaded for good, and a name in it.
    let f = unsafe { dlsym(dlopen(c"/System/Library/Frameworks/Network.framework/Network".as_ptr(), NOW), name.as_ptr()) };
    (!f.is_null()).then_some(f)
}

/// Whether this macOS can do it: without, no page is opened.
pub fn can_open() -> bool {
    WKWebsiteDataStore::class().instance_method(objc2::sel!(setProxyConfigurations:)).is_some()
}

/// Nothing answers on this port of this Mac, and only the system could
/// make something.
pub(crate) const PORT: u16 = 1;

/// Whether `store` now reaches only the font hosts. `None`: this macOS
/// can't, and the page must not be opened.
pub(crate) fn only_fonts(store: &WKWebsiteDataStore, port: u16) -> Option<()> {
    if !can_open() {
        return None;
    }
    let endpoint = function(c"nw_endpoint_create_host")?;
    let create = function(c"nw_proxy_config_create_socksv5")?;
    let failover = function(c"nw_proxy_config_set_failover_allowed")?;
    let exclude = function(c"nw_proxy_config_add_excluded_domain")?;
    // SAFETY: the C signatures in Network.framework's headers; both
    // `create`s give an object we own, or null.
    unsafe {
        let endpoint: unsafe extern "C" fn(*const c_char, *const c_char) -> Object = std::mem::transmute(endpoint);
        let create: unsafe extern "C" fn(Object) -> Object = std::mem::transmute(create);
        let failover: unsafe extern "C" fn(Object, bool) = std::mem::transmute(failover);
        let exclude: unsafe extern "C" fn(Object, *const c_char) = std::mem::transmute(exclude);
        let port = CString::new(port.to_string()).ok()?;
        let nowhere = Retained::from_raw(endpoint(c"127.0.0.1".as_ptr(), port.as_ptr()))?;
        let proxy = Retained::from_raw(create(Retained::as_ptr(&nowhere).cast_mut()))?;
        let p = Retained::as_ptr(&proxy).cast_mut();
        failover(p, false);
        for host in FONTS {
            exclude(p, CString::new(host).ok()?.as_ptr());
        }
        let list = NSArray::from_retained_slice(&[proxy]);
        let _: () = msg_send![store, setProxyConfigurations: &*list];
    }
    Some(())
}
