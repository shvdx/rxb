use std::{
    ffi::{CStr, CString, c_char, c_void},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
    sync::mpsc::{self, Receiver},
};

use block2::RcBlock;
use objc2::{
    msg_send,
    rc::Allocated,
    runtime::{AnyClass, AnyObject, Bool},
};

use crate::{
    common::{
        finger::{Phase, Touch},
        keys::Stroke,
        skin::Usage,
        turn::Turn,
    },
    ios::{
        objc::{Object, caught, description, load, new_queue},
        simctl::developer_folder,
    },
};

const FOLDERS: [&str; 2] = [
    "../SharedFrameworks/SimulatorKit.framework/SimulatorKit",
    "Library/PrivateFrameworks/SimulatorKit.framework/SimulatorKit",
];

const SCREEN: u32 = 0x32;
const DOWN: u32 = 1;
const UP: u32 = 2;

type MouseMessage = unsafe extern "C" fn(
    at: *const [f64; 2],
    second: *const [f64; 2],
    target: u32,
    phase: u32,
    width: f64,
    height: f64,
    edge: u32,
) -> *mut c_void;
type UsageMessage =
    unsafe extern "C" fn(target: u32, page: u32, usage: u32, phase: u32) -> *mut c_void;

type KeyMessage = unsafe extern "C" fn(usage: u32, phase: u32) -> *mut c_void;

pub struct Hid {
    client: Object,
    queue: *mut AnyObject,
    completion: RcBlock<dyn Fn(*mut AnyObject)>,
    errors: Receiver<String>,

    mouse_message: MouseMessage,
    usage_message: UsageMessage,
}

impl Hid {
    pub fn connect(device: &AnyObject) -> io::Result<Hid> {
        load_simulator_kit()?;

        let mouse_message = symbol(c"IndigoHIDMessageForMouseNSEvent")?;
        let usage_message = symbol(c"IndigoHIDMessageForHIDArbitrary")?;
        let (sender, errors) = mpsc::channel();

        let completion = RcBlock::new(move |error: *mut AnyObject| {
            if let Some(error) = unsafe { error.as_ref() } {
                let _ = sender.send(description(error));
            }
        });

        Ok(Hid {
            client: caught(|| new_client(device))?,
            queue: new_queue(c"rxb.sim.input")?,
            completion,
            errors,

            mouse_message: unsafe {
                std::mem::transmute::<*mut c_void, MouseMessage>(mouse_message)
            },
            usage_message: unsafe {
                std::mem::transmute::<*mut c_void, UsageMessage>(usage_message)
            },
        })
    }

    pub fn touch(&self, touch: Touch) -> io::Result<()> {
        let at = [touch.at.x.clamp(0.0, 1.0), touch.at.y.clamp(0.0, 1.0)];
        let phase = if touch.phase == Phase::Up { UP } else { DOWN };
        let edge = match touch.edge {
            None => 0,
            Some(Turn::Down) => 1,
            Some(Turn::Left) => 2,
            Some(Turn::Upright) => 3,
            Some(Turn::Right) => 4,
        };

        let message =
            unsafe { (self.mouse_message)(&at, ptr::null(), SCREEN, phase, 1.0, 1.0, edge) };

        self.send(message)
    }

    pub fn button(&self, usage: Usage, is_down: bool) -> io::Result<()> {
        let phase = if is_down { DOWN } else { UP };
        let message = unsafe { (self.usage_message)(SCREEN, usage.page, usage.code, phase) };

        self.send(message)
    }

    pub fn key(&self, stroke: Stroke) -> io::Result<()> {
        let key_message = symbol(c"IndigoHIDMessageForKeyboardArbitrary")?;
        let key_message = unsafe { std::mem::transmute::<*mut c_void, KeyMessage>(key_message) };
        let phase = if stroke.is_down { DOWN } else { UP };

        self.send(unsafe { key_message(stroke.usage, phase) })
    }

    fn send(&self, message: *mut c_void) -> io::Result<()> {
        if message.is_null() {
            return Err(io::Error::other("SimulatorKit made no input message"));
        }

        caught(|| {
            let () = unsafe {
                msg_send![
                    &*self.client,
                    sendWithMessage: message,
                    freeWhenDone: Bool::YES,
                    completionQueue: self.queue,
                    completion: &*self.completion
                ]
            };

            Ok(())
        })
    }

    pub fn error(&self) -> Option<String> {
        self.errors.try_iter().last()
    }
}

fn load_simulator_kit() -> io::Result<()> {
    let folder = developer_folder()?;
    let paths = FOLDERS.map(|path| Path::new(&folder).join(path));

    let Some(path) = paths.iter().find(|path| path.exists()) else {
        return Err(io::Error::other("this Xcode has no SimulatorKit"));
    };

    load(&CString::new(path.as_os_str().as_bytes())?)
}

fn symbol(name: &CStr) -> io::Result<*mut c_void> {
    let name_ptr: *const c_char = name.as_ptr();
    let address = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name_ptr) };

    if address.is_null() {
        let name = name.to_string_lossy();
        return Err(io::Error::other(format!("SimulatorKit has no {name}")));
    }

    Ok(address)
}

fn new_client(device: &AnyObject) -> io::Result<Object> {
    let Some(class) = AnyClass::get(c"_TtC12SimulatorKit24SimDeviceLegacyHIDClient") else {
        return Err(io::Error::other("SimulatorKit has no input client"));
    };

    let mut error: *mut AnyObject = ptr::null_mut();
    let client: Allocated<AnyObject> = unsafe { msg_send![class, alloc] };
    let client: Option<Object> =
        unsafe { msg_send![client, initWithDevice: device, error: &mut error] };

    client.ok_or_else(|| match unsafe { error.as_ref() } {
        Some(error) => io::Error::other(description(error)),
        None => io::Error::other("the simulator takes no input"),
    })
}
