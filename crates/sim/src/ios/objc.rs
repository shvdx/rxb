use std::{
    ffi::{CStr, c_char, c_void},
    io,
    panic::AssertUnwindSafe,
    path::Path,
    process::Command,
    ptr,
};

use objc2::{
    exception, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyObject, Bool, Sel},
};
use objc2_foundation::NSString;

pub type Object = Retained<AnyObject>;

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut AnyObject;
}

pub fn load(framework: &CStr) -> io::Result<()> {
    let handle = unsafe { libc::dlopen(framework.as_ptr(), libc::RTLD_NOW) };

    if !handle.is_null() {
        return Ok(());
    }

    let reason = unsafe { libc::dlerror() };

    if reason.is_null() {
        return Err(io::Error::other("could not load a simulator framework"));
    }

    let reason = unsafe { CStr::from_ptr(reason) }.to_string_lossy();

    Err(io::Error::other(format!("could not load it: {reason}")))
}

pub fn developer_folder() -> io::Result<String> {
    let output = Command::new("xcode-select").arg("-p").output()?;
    let folder = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    if output.status.success() && Path::new(&folder).is_dir() {
        Ok(folder)
    } else {
        Err(io::Error::other("xcode-select has no Xcode folder"))
    }
}

pub fn new_queue(label: &CStr) -> io::Result<*mut AnyObject> {
    let queue = unsafe { dispatch_queue_create(label.as_ptr(), ptr::null()) };

    if queue.is_null() {
        Err(io::Error::other("could not create a dispatch queue"))
    } else {
        Ok(queue)
    }
}

pub fn caught<T>(run: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let result = exception::catch(AssertUnwindSafe(|| autoreleasepool(|_| run())));

    result.unwrap_or_else(|raised| {
        let reason = match raised {
            Some(raised) => raised.to_string(),
            None => "an unknown exception".to_owned(),
        };

        Err(io::Error::other(format!("CoreSimulator failed: {reason}")))
    })
}

pub fn value_of(object: &AnyObject, key: &str) -> io::Result<Object> {
    let name = NSString::from_str(key);
    let value: Option<Object> = unsafe { msg_send![object, valueForKey: &*name] };

    value.ok_or_else(|| missing(key))
}

pub fn text_of(object: &AnyObject, key: &str) -> io::Result<String> {
    Ok(description(&*value_of(object, key)?))
}

pub fn description(object: &AnyObject) -> String {
    let text: Retained<NSString> = unsafe { msg_send![object, description] };

    text.to_string()
}

pub fn items(array: &AnyObject) -> Vec<Object> {
    let count: usize = unsafe { msg_send![array, count] };
    let item = |index: usize| unsafe { msg_send![array, objectAtIndex: index] };

    (0..count).map(item).collect()
}

pub fn responds(object: &AnyObject, selector: Sel) -> bool {
    let answer: Bool = unsafe { msg_send![object, respondsToSelector: selector] };

    answer.as_bool()
}

pub fn reason_of(error: *mut AnyObject, what: &str) -> io::Error {
    match unsafe { error.as_ref() } {
        Some(error) => io::Error::other(description(error)),
        None => missing(what),
    }
}

pub fn missing(what: &str) -> io::Error {
    io::Error::other(format!("this Xcode's CoreSimulator has no {what}"))
}
