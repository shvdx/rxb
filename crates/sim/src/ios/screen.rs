use std::{
    ffi::{CStr, c_char, c_void},
    io, mem,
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

use crate::{
    common::{finger::Point, skin::Model, turn::Turn},
    ios::hid::Hid,
};

const CORE_SIMULATOR: &CStr =
    c"/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator";
const DISPLAY_PORT: &str = "com.apple.framebuffer.display";
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
const READ_ONLY: u32 = 1;

pub type Object = Retained<AnyObject>;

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
    fn vImageRotate90_ARGB8888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        quarters: u8,
        background: *const u8,
        flags: u32,
    ) -> isize;
    fn vImageConvert_RGB888toBGRA8888(
        source: *const ImageBuffer,
        alpha: *const ImageBuffer,
        alpha_value: u8,
        target: *const ImageBuffer,
        premultiply: bool,
        flags: u32,
    ) -> isize;
    fn vImageConvert_BGRA8888toRGB888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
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
    is_different: Arc<AtomicBool>,

    turn: Option<Turn>,
    surface: Option<Object>,
    copied: Option<(u32, u32)>,
    pixels: Vec<u8>,
    turned: Vec<u8>,
    colors: Vec<u8>,
}

impl Screen {
    pub fn connect(udid: &str) -> io::Result<Screen> {
        load(CORE_SIMULATOR)?;

        caught(|| {
            let device = find_device(udid)?;
            let (sender, changes) = mpsc::sync_channel(1);

            let mut screen = Screen {
                displays: displays_of(&device)?,
                device,
                callbacks: Vec::new(),

                changes,
                is_replaced: Arc::new(AtomicBool::new(true)),
                is_different: Arc::new(AtomicBool::new(true)),

                turn: None,
                surface: None,
                copied: None,
                pixels: Vec::new(),
                turned: Vec::new(),
                colors: Vec::new(),
            };
            screen.watch(&sender)?;

            Ok(screen)
        })
    }

    fn watch(&mut self, sender: &SyncSender<()>) -> io::Result<()> {
        assert!(self.callbacks.is_empty());

        let queue = new_queue(c"rxb.sim.screen")?;
        let frames = sender.clone();
        let surfaces = sender.clone();
        let properties = sender.clone();

        let is_replaced = Arc::clone(&self.is_replaced);
        let is_different = Arc::clone(&self.is_different);

        let on_frame = callback(move || {
            let _ = frames.try_send(());
        });
        let on_surfaces = callback(move || {
            is_replaced.store(true, Ordering::Release);
            let _ = surfaces.try_send(());
        });
        let on_properties = callback(move || {
            is_different.store(true, Ordering::Release);
            let _ = properties.try_send(());
        });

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

    pub fn device(&self) -> &Object {
        &self.device
    }

    pub fn input(&self) -> io::Result<Hid> {
        Hid::connect(&self.device)
    }

    pub fn keep_keyboard(&self) -> io::Result<()> {
        caught(|| {
            let mut error: *mut AnyObject = ptr::null_mut();
            let is_done: Bool = unsafe {
                msg_send![
                    &*self.device,
                    setHardwareKeyboardEnabled: Bool::NO,
                    keyboardType: 0u32,
                    error: &mut error
                ]
            };

            match unsafe { error.as_ref() } {
                _ if is_done.as_bool() => Ok(()),
                Some(error) => Err(io::Error::other(description(error))),
                None => Err(io::Error::other("the simulator refused")),
            }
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

    pub fn has_turned(&mut self) -> io::Result<bool> {
        if !self.is_different.swap(false, Ordering::AcqRel) {
            return Ok(false);
        }

        let turn = self.picture_turn()?;

        Ok(self.turn.replace(turn) != Some(turn))
    }

    pub fn home_edge(&self, at: Point) -> io::Result<Option<Turn>> {
        let Some((width, height)) = self.size() else {
            return Ok(None);
        };

        Ok(self
            .picture_turn()?
            .home_edge(at, (width as f64, height as f64)))
    }

    pub fn picture_turn(&self) -> io::Result<Turn> {
        caught(|| {
            let turns = self.displays.iter().filter_map(|display| turn_of(display));

            Ok(turns.max_by_key(|(area, _)| *area).unwrap_or_default().1)
        })
    }

    pub fn copy_scaled(&mut self, size: (usize, usize), turn: Turn) -> io::Result<&[u8]> {
        assert!(size.0 > 0);
        assert!(size.1 > 0);

        let stamp = self.stamp();
        let Some(surface) = &self.surface else {
            return Err(io::Error::other("the simulator has no screen yet"));
        };

        self.pixels.resize(size.0 * size.1 * 4, 0);
        self.colors.resize(size.0 * size.1 * 3, 0);
        scale(surface, &mut self.pixels, turn.size(size))?;

        if turn != Turn::Upright {
            self.turned.resize(self.pixels.len(), 0);
            rotate(&self.pixels, &mut self.turned, size, turn)?;
            mem::swap(&mut self.pixels, &mut self.turned);
        }

        to_rgb(&self.pixels, &mut self.colors, size)?;
        self.copied = stamp;

        Ok(&self.colors)
    }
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

pub fn developer_folder() -> io::Result<String> {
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

fn turn_of(display: &AnyObject) -> Option<(usize, Turn)> {
    let surface: Option<Object> = unsafe { msg_send![display, framebufferSurface] };

    if !responds(display, sel!(screenProperties)) {
        return None;
    }

    let properties: Option<Object> = unsafe { msg_send![display, screenProperties] };
    let properties = properties.filter(|object| responds(object, sel!(uiOrientation)))?;
    let orientation: u32 = unsafe { msg_send![&*properties, uiOrientation] };

    Some((area_of(&*surface?), Turn::of_picture(orientation)))
}

fn rotate(
    pixels: &[u8],
    turned: &mut [u8],
    (width, height): (usize, usize),
    turn: Turn,
) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);
    assert!(turned.len() == pixels.len());

    let (phone_width, phone_height) = turn.size((width, height));
    let source = ImageBuffer {
        data: pixels.as_ptr().cast_mut().cast(),
        height: phone_height,
        width: phone_width,
        row_bytes: phone_width * 4,
    };
    let target = ImageBuffer {
        data: turned.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 4,
    };

    let quarters = match turn {
        Turn::Upright => 0,
        Turn::Left => 1,
        Turn::Down => 2,
        Turn::Right => 3,
    };
    let black = [0, 0, 0, u8::MAX];

    match unsafe { vImageRotate90_ARGB8888(&source, &target, quarters, black.as_ptr(), 0) } {
        0 => Ok(()),
        status => Err(io::Error::other(format!(
            "could not turn the screen, vImage error {status}"
        ))),
    }
}

fn scale(
    surface: &AnyObject,
    pixels: &mut [u8],
    (width, height): (usize, usize),
) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);

    let format = unsafe { IOSurfaceGetPixelFormat(surface) };

    if format != BGRA {
        return Err(io::Error::other(format!(
            "unknown pixel format {format:#x}"
        )));
    }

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
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "could not scale the screen, vImage error {status}"
        )))
    }
}

fn to_rgb(pixels: &[u8], colors: &mut [u8], (width, height): (usize, usize)) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);
    assert!(colors.len() == width * height * 3);

    let source = ImageBuffer {
        data: pixels.as_ptr().cast_mut().cast(),
        height,
        width,
        row_bytes: width * 4,
    };
    let target = ImageBuffer {
        data: colors.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 3,
    };

    match unsafe { vImageConvert_BGRA8888toRGB888(&source, &target, 0) } {
        0 => Ok(()),
        status => Err(io::Error::other(format!("vImage error {status}"))),
    }
}

pub fn to_whole(
    source: &[u8],
    (source_width, source_height): (usize, usize),
    target: &mut [u8],
    (width, height): (usize, usize),
) -> bool {
    assert!(source.len() == source_width * source_height * 3);
    assert!(target.len() == width * height * 3);

    if source_width.abs_diff(width) > 1 || source_height.abs_diff(height) > 1 {
        return false;
    }

    let shared = width.min(source_width) * 3;
    let last_row = source_height - 1;

    for (index, row) in target.chunks_exact_mut(width * 3).enumerate() {
        let start = index.min(last_row) * source_width * 3;
        row[..shared].copy_from_slice(&source[start..start + shared]);

        if width > source_width {
            row.copy_within(shared - 3..shared, shared);
        }
    }

    true
}

pub fn scale_rgb(
    (colors, (source_width, source_height)): (&[u8], (usize, usize)),
    pixels: &mut Vec<u8>,
    (target, (width, height)): (&mut [u8], (usize, usize)),
) -> io::Result<()> {
    assert!(colors.len() == source_width * source_height * 3);

    let source_size = source_width * source_height * 4;
    pixels.resize(source_size + width * height * 4, 0);
    let (whole, scaled) = pixels.split_at_mut(source_size);

    let source = ImageBuffer {
        data: colors.as_ptr().cast_mut().cast(),
        height: source_height,
        width: source_width,
        row_bytes: source_width * 3,
    };
    let whole = ImageBuffer {
        data: whole.as_mut_ptr().cast(),
        height: source_height,
        width: source_width,
        row_bytes: source_width * 4,
    };
    let small = ImageBuffer {
        data: scaled.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 4,
    };

    let status = unsafe {
        match vImageConvert_RGB888toBGRA8888(&source, ptr::null(), u8::MAX, &whole, false, 0) {
            0 => vImageScale_ARGB8888(&whole, &small, ptr::null_mut(), 0),
            status => status,
        }
    };

    if status != 0 {
        return Err(io::Error::other(format!(
            "could not scale the screen, vImage error {status}"
        )));
    }

    to_rgb(scaled, target, (width, height))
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

pub fn description(object: &AnyObject) -> String {
    let text: Retained<NSString> = unsafe { msg_send![object, description] };

    text.to_string()
}

pub fn items(array: &AnyObject) -> Vec<Object> {
    let count: usize = unsafe { msg_send![array, count] };
    let item = |index: usize| unsafe { msg_send![array, objectAtIndex: index] };

    (0..count).map(item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_turns_like_the_phone() {
        let pixels = [1, 2, 3, 4, 5, 6].map(|value| [value; 4]);
        let turned = |size, turn| {
            let mut turned = [0; 24];
            rotate(pixels.as_flattened(), &mut turned, size, turn).unwrap();

            turned
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[0])
                .collect::<Vec<_>>()
        };

        assert_eq!(turned((3, 2), Turn::Left), [2, 4, 6, 1, 3, 5]);
        assert_eq!(turned((3, 2), Turn::Right), [5, 3, 1, 6, 4, 2]);
        assert_eq!(turned((2, 3), Turn::Down), [6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn a_picture_one_pixel_off_is_not_scaled() {
        let source = [1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4];
        let mut wider = [0; 27];

        assert!(to_whole(&source, (2, 2), &mut wider, (3, 3)));
        assert_eq!(wider[..9], [1, 1, 1, 2, 2, 2, 2, 2, 2]);
        assert_eq!(wider[9..18], wider[18..]);

        let mut smaller = [0; 3];
        assert!(to_whole(&source, (2, 2), &mut smaller, (1, 1)));
        assert_eq!(smaller, [1; 3]);

        assert!(!to_whole(&source, (2, 2), &mut [0; 24], (4, 2)));
    }

    #[test]
    fn a_scaled_picture_keeps_its_colors() {
        let colors = [10, 20, 30].repeat(40 * 20);
        let mut target = [0; 20 * 10 * 3];

        scale_rgb(
            (&colors, (40, 20)),
            &mut Vec::new(),
            (&mut target, (20, 10)),
        )
        .unwrap();
        assert_eq!(target.to_vec(), [10, 20, 30].repeat(20 * 10));
    }

    #[test]
    fn colors_are_reordered_and_lose_their_alpha() {
        let mut colors = [0; 12];
        to_rgb(
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            &mut colors,
            (2, 2),
        )
        .unwrap();

        assert_eq!(colors, [3, 2, 1, 7, 6, 5, 11, 10, 9, 15, 14, 13]);
    }
}
