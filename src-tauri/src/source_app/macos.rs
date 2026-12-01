use std::ffi::CStr;
use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
use crate::models::{AppPlatform, SourceApp};

unsafe fn string(value: *mut AnyObject) -> Option<String> {
    if value.is_null() { return None; }
    let bytes: *const std::ffi::c_char = msg_send![value, UTF8String];
    if bytes.is_null() { return None; }
    Some(CStr::from_ptr(bytes).to_string_lossy().into_owned())
}

pub fn detect() -> Option<SourceApp> {
    autoreleasepool(|_| unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let app: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if app.is_null() { return None; }
        let identifier = string(msg_send![app, bundleIdentifier])?;
        let name = string(msg_send![app, localizedName])?;
        Some(SourceApp { platform: AppPlatform::Macos, identifier, name })
    })
}

pub fn clipboard_revision() -> Option<u64> {
    autoreleasepool(|_| unsafe {
        let pasteboard: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
        if pasteboard.is_null() { return None; }
        let count: isize = msg_send![pasteboard, changeCount];
        u64::try_from(count).ok()
    })
}
