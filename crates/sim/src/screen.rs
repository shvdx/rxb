use std::{
    ffi::{CStr, c_char, c_void},
    io,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    process::Command,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::Duration,
};

use block2::{ManualBlockEncoding, RcBlock};
use objc2::{
    exception, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, Bool, Sel},
    sel,
};
use objc2_foundation::{NSSize, NSString, NSUUID};

use crate::skin::Model;

const CORE_SIMULATOR: &CStr =
    c"/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator";
const DISPLAY_PORT: &str = "com.apple.framebuffer.display";
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
const READ_ONLY: u32 = 1;

type Object = Retained<AnyObject>;

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceGetID(surface: *const AnyObject) -> u32;
    fn IOSurfaceGetSeed(surface: *const AnyObject) -> u32;
    fn IOSurfaceGetWidth(surface: *const AnyObject) -> usize;
    fn IOSurfaceGetHeight(surface: *const AnyObject) -> usize;
    fn IOSurfaceGetBytesPerRow(surface: *const AnyObject) -> usize;
    fn IOSurfaceGetPixelFormat(surface: *const AnyObject) -> u32;
    fn IOSurfaceGetBaseAddress(surface: *const AnyObject) -> *mut c_void;
    fn IOSurfaceLock(surface: *const AnyObject, options: u32, seed: *mut u32) -> i32;
    fn IOSurfaceUnlock(surface: *const AnyObject, options: u32, seed: *mut u32) -> i32;
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImageScale_ARGB8888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        scratch: *mut c_void,
        flags: u32,
    ) -> isize;
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut AnyObject;
}

#[repr(C)]
struct ImageBuffer {
    data: *mut c_void,
    height: usize,
    width: usize,
    row_bytes: usize,
}

struct NoArguments;

unsafe impl ManualBlockEncoding for NoArguments {
    type Arguments = ();
    type Return = ();
    const ENCODING_CSTR: &'static CStr = c"v8@?0";
}

type Callback = RcBlock<dyn Fn()>;

pub struct Screen {
    device: Object,
    displays: Vec<Object>,
    callbacks: Vec<Callback>,

    changes: Receiver<()>,
    is_replaced: Arc<AtomicBool>,

    surface: Option<Object>,
    copied: Option<(u32, u32)>,
}

impl Screen {
    pub fn connect(udid: &str) -> io::Result<Screen> {
        load_core_simulator()?;

        caught(|| {
            let device = find_device(udid)?;
            let (sender, changes) = mpsc::sync_channel(1);

            let mut screen = Screen {
                displays: displays_of(&device)?,
                device,
                callbacks: Vec::new(),

                changes,
                is_replaced: Arc::new(AtomicBool::new(true)),

                surface: None,
                copied: None,
            };
            screen.watch(&sender)?;

            Ok(screen)
        })
    }

    fn watch(&mut self, sender: &SyncSender<()>) -> io::Result<()> {
        assert!(self.callbacks.is_empty());

        let queue = unsafe { dispatch_queue_create(c"rxb.sim.screen".as_ptr(), ptr::null()) };

        if queue.is_null() {
            return Err(io::Error::other("could not create a dispatch queue"));
        }

        let frames = sender.clone();
        let surfaces = sender.clone();
        let is_replaced = Arc::clone(&self.is_replaced);

        let on_frame = callback(move || {
            let _ = frames.try_send(());
        });
        let on_surfaces = callback(move || {
            is_replaced.store(true, Ordering::Release);
            let _ = surfaces.try_send(());
        });
        let on_properties = callback(|| {});

        for display in &self.displays {
            let id = NSUUID::new();

            let () = unsafe {
                msg_send![
                    &**display,
                    registerScreenCallbacksWithUUID: &*id,
                    callbackQueue: queue,
                    frameCallback: &*on_frame,
                    surfacesChangedCallback: &*on_surfaces,
                    propertiesChangedCallback: &*on_properties
                ]
            };
        }

        self.callbacks = vec![on_frame, on_surfaces, on_properties];

        Ok(())
    }

    pub fn model(&self) -> io::Result<Model> {
        caught(|| {
            let kind = value_of(&self.device, "deviceType")?;
            let size: NSSize = unsafe { msg_send![&*kind, mainScreenSize] };
            let scale = value_of(&kind, "mainScreenScale")?;
            let scale: f64 = unsafe { msg_send![&*scale, doubleValue] };

            if size.width < 1.0 || size.height < 1.0 || scale <= 0.0 {
                return Err(missing("screen size"));
            }

            let mask: Option<Object> = unsafe { msg_send![&*kind, framebufferMaskURL] };
            let mask = mask.map(|url| text_of(&url, "path")).transpose()?;

            Ok(Model {
                frame_id: text_of(&kind, "chromeIdentifier")?,
                mask: mask.map(PathBuf::from),

                width: size.width,
                height: size.height,
                scale,
            })
        })
    }

    pub fn is_booted(&self) -> io::Result<bool> {
        caught(|| Ok(text_of(&self.device, "stateString")? == "Booted"))
    }

    pub fn has_changed(&mut self, wait: Duration) -> io::Result<bool> {
        let _ = self.changes.recv_timeout(wait);

        if self.is_replaced.swap(false, Ordering::AcqRel) || self.surface.is_none() {
            self.surface = caught(|| Ok(largest_surface(&self.displays)))?;
        }

        Ok(self.surface.is_some() && self.stamp() != self.copied)
    }

    fn stamp(&self) -> Option<(u32, u32)> {
        let surface = Retained::as_ptr(self.surface.as_ref()?);

        Some(unsafe { (IOSurfaceGetID(surface), IOSurfaceGetSeed(surface)) })
    }

    pub fn size(&self) -> Option<(usize, usize)> {
        self.surface.as_deref().map(size_of)
    }

    pub fn copy_scaled(
        &mut self,
        width: usize,
        height: usize,
        corners: Option<&[u8]>,
    ) -> io::Result<Vec<u8>> {
        assert!(width > 0);
        assert!(height > 0);

        let stamp = self.stamp();
        let Some(surface) = &self.surface else {
            return Err(io::Error::other("the simulator has no screen yet"));
        };

        let mut pixels = scaled(surface, width, height)?;

        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }

        if let Some(corners) = corners {
            assert!(corners.len() == width * height);

            for (pixel, alpha) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(corners) {
                pixel[3] = *alpha;
            }
        }

        self.copied = stamp;

        Ok(pixels)
    }
}

fn load_core_simulator() -> io::Result<()> {
    let handle = unsafe { libc::dlopen(CORE_SIMULATOR.as_ptr(), libc::RTLD_NOW) };

    if !handle.is_null() {
        return Ok(());
    }

    let reason = unsafe { libc::dlerror() };

    if reason.is_null() {
        return Err(io::Error::other("could not load CoreSimulator"));
    }

    let reason = unsafe { CStr::from_ptr(reason) }.to_string_lossy();

    Err(io::Error::other(format!(
        "could not load CoreSimulator: {reason}"
    )))
}

fn caught<T>(run: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let result = exception::catch(AssertUnwindSafe(|| autoreleasepool(|_| run())));

    result.unwrap_or_else(|raised| {
        let reason = match raised {
            Some(raised) => raised.to_string(),
            None => "an unknown exception".to_owned(),
        };

        Err(io::Error::other(format!("CoreSimulator failed: {reason}")))
    })
}

fn find_device(udid: &str) -> io::Result<Object> {
    let Some(contexts) = AnyClass::get(c"SimServiceContext") else {
        return Err(missing("SimServiceContext"));
    };

    let folder = NSString::from_str(&developer_folder()?);
    let no_error = ptr::null_mut::<*mut AnyObject>();

    let context: Option<Object> = unsafe {
        msg_send![contexts, sharedServiceContextForDeveloperDir: &*folder, error: no_error]
    };
    let context = context.ok_or_else(|| missing("a service context"))?;

    let set: Option<Object> = unsafe { msg_send![&*context, defaultDeviceSetWithError: no_error] };
    let set = set.ok_or_else(|| missing("a device set"))?;

    let devices = value_of(&set, "devices")?;

    for device in items(&devices) {
        let id = value_of(&device, "UDID")?;

        if text_of(&id, "UUIDString")?.eq_ignore_ascii_case(udid) {
            return Ok(device);
        }
    }

    Err(io::Error::other(format!(
        "CoreSimulator has no device {udid}"
    )))
}

fn developer_folder() -> io::Result<String> {
    let output = Command::new("xcode-select").arg("-p").output()?;
    let folder = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    if output.status.success() && Path::new(&folder).is_dir() {
        Ok(folder)
    } else {
        Err(io::Error::other("xcode-select has no Xcode folder"))
    }
}

fn displays_of(device: &AnyObject) -> io::Result<Vec<Object>> {
    let io: Option<Object> = unsafe { msg_send![device, io] };
    let io = io.ok_or_else(|| missing("device io"))?;

    if responds(&io, sel!(updateIOPorts)) {
        let () = unsafe { msg_send![&*io, updateIOPorts] };
    }

    let ports = value_of(&io, "deviceIOPorts")?;
    let mut displays = Vec::new();

    for port in items(&ports) {
        let id: Option<Object> = unsafe { msg_send![&*port, portIdentifier] };

        if id.is_none_or(|id| description(&id) != DISPLAY_PORT) {
            continue;
        }

        let display: Option<Object> = unsafe { msg_send![&*port, descriptor] };

        if let Some(display) = display
            && responds(&display, sel!(framebufferSurface))
        {
            displays.push(display);
        }
    }

    let register = sel!(
        registerScreenCallbacksWithUUID:
        callbackQueue:
        frameCallback:
        surfacesChangedCallback:
        propertiesChangedCallback:
    );

    if displays.is_empty() {
        Err(missing("a display"))
    } else if displays.iter().all(|display| responds(display, register)) {
        Ok(displays)
    } else {
        Err(missing("screen callbacks"))
    }
}

fn largest_surface(displays: &[Object]) -> Option<Object> {
    let surfaces = displays.iter().filter_map(|display| {
        let surface: Option<Object> = unsafe { msg_send![&**display, framebufferSurface] };

        surface
    });

    surfaces
        .filter(|surface| area_of(surface) > 0)
        .max_by_key(|surface| area_of(surface))
}

fn area_of(surface: &AnyObject) -> usize {
    let (width, height) = size_of(surface);

    width * height
}

fn size_of(surface: &AnyObject) -> (usize, usize) {
    unsafe { (IOSurfaceGetWidth(surface), IOSurfaceGetHeight(surface)) }
}

fn scaled(surface: &AnyObject, width: usize, height: usize) -> io::Result<Vec<u8>> {
    let format = unsafe { IOSurfaceGetPixelFormat(surface) };

    if format != BGRA {
        return Err(io::Error::other(format!(
            "unknown pixel format {format:#x}"
        )));
    }

    let mut pixels = vec![0; width * height * 4];
    let target = ImageBuffer {
        data: pixels.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 4,
    };

    if unsafe { IOSurfaceLock(surface, READ_ONLY, ptr::null_mut()) } != 0 {
        return Err(io::Error::other("could not lock the simulator's screen"));
    }

    let (source_width, source_height) = size_of(surface);
    let source = ImageBuffer {
        data: unsafe { IOSurfaceGetBaseAddress(surface) },
        height: source_height,
        width: source_width,
        row_bytes: unsafe { IOSurfaceGetBytesPerRow(surface) },
    };

    let status = unsafe { vImageScale_ARGB8888(&source, &target, ptr::null_mut(), 0) };
    unsafe { IOSurfaceUnlock(surface, READ_ONLY, ptr::null_mut()) };

    if status == 0 {
        Ok(pixels)
    } else {
        Err(io::Error::other(format!(
            "could not scale the screen, vImage error {status}"
        )))
    }
}

fn callback(run: impl Fn() + 'static) -> Callback {
    RcBlock::with_encoding::<_, _, _, NoArguments>(run)
}

fn missing(what: &str) -> io::Error {
    io::Error::other(format!("this Xcode's CoreSimulator has no {what}"))
}

fn responds(object: &AnyObject, selector: Sel) -> bool {
    let answer: Bool = unsafe { msg_send![object, respondsToSelector: selector] };

    answer.as_bool()
}

fn value_of(object: &AnyObject, key: &str) -> io::Result<Object> {
    let name = NSString::from_str(key);
    let value: Option<Object> = unsafe { msg_send![object, valueForKey: &*name] };

    value.ok_or_else(|| missing(key))
}

fn text_of(object: &AnyObject, key: &str) -> io::Result<String> {
    Ok(description(&*value_of(object, key)?))
}

fn description(object: &AnyObject) -> String {
    let text: Retained<NSString> = unsafe { msg_send![object, description] };

    text.to_string()
}

fn items(array: &AnyObject) -> Vec<Object> {
    let count: usize = unsafe { msg_send![array, count] };
    let item = |index: usize| unsafe { msg_send![array, objectAtIndex: index] };

    (0..count).map(item).collect()
}
