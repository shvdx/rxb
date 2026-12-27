use std::{
    ffi::{CStr, c_void},
    io, mem,
    path::PathBuf,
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
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool},
    sel,
};
use objc2_foundation::{NSSize, NSString, NSUUID};

use crate::{
    common::{
        screen::scale_mac::{ImageBuffer, check, to_rgb, vImageScale_ARGB8888},
        shape::Point,
        turn::Turn,
    },
    ios::{
        frame::Model,
        hid::Hid,
        objc::{
            Object, caught, description, developer_folder, items, load, missing, new_queue,
            reason_of, responds, text_of, value_of,
        },
        picture::rotate,
    },
};

const CORE_SIMULATOR: &CStr =
    c"/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator";
const DISPLAY_PORT: &str = "com.apple.framebuffer.display";
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
const READ_ONLY: u32 = 1;
const HOME_EDGE: f64 = 0.035;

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

        Ok(home_edge(
            self.picture_turn()?,
            at,
            (width as f64, height as f64),
        ))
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

fn home_edge(turn: Turn, at: Point, (width, height): (f64, f64)) -> Option<Turn> {
    assert!(width > 0.0);
    assert!(height > 0.0);

    let (distance, length) = match turn {
        Turn::Upright => (1.0 - at.y, height),
        Turn::Left => (at.x, width),
        Turn::Down => (at.y, height),
        Turn::Right => (1.0 - at.x, width),
    };
    let reach = HOME_EDGE * width.max(height);

    (distance * length <= reach).then_some(turn)
}

pub fn model(udid: &str) -> io::Result<Model> {
    load(CORE_SIMULATOR)?;

    caught(|| {
        let device = find_device(udid)?;
        let kind = value_of(&device, "deviceType")?;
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

fn find_device(udid: &str) -> io::Result<Object> {
    let Some(contexts) = AnyClass::get(c"SimServiceContext") else {
        return Err(missing("SimServiceContext"));
    };

    let folder = NSString::from_str(&developer_folder()?);
    let mut error: *mut AnyObject = ptr::null_mut();

    let context: Option<Object> = unsafe {
        msg_send![contexts, sharedServiceContextForDeveloperDir: &*folder, error: &mut error]
    };
    let context = context.ok_or_else(|| reason_of(error, "service context"))?;

    let set: Option<Object> =
        unsafe { msg_send![&*context, defaultDeviceSetWithError: &mut error] };
    let set = set.ok_or_else(|| reason_of(error, "device set"))?;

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
        Err(missing("display"))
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

    Some((area_of(&*surface?), turn_in_picture(orientation)))
}

fn turn_in_picture(orientation: u32) -> Turn {
    match orientation {
        2 => Turn::Down,
        3 => Turn::Right,
        4 => Turn::Left,
        _ => Turn::Upright,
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

    let target = ImageBuffer::new(pixels.as_mut_ptr(), (width, height), 4);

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

    check(status, "scale")
}

fn callback(run: impl Fn() + 'static) -> Callback {
    RcBlock::with_encoding::<_, _, _, NoArguments>(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_edge_is_as_deep_on_every_side() {
        let size = (1000.0, 2000.0);
        let edge = |turn: Turn, x, y| home_edge(turn, Point { x, y }, size);

        assert_eq!(edge(Turn::Upright, 0.5, 0.97), Some(Turn::Upright));
        assert_eq!(edge(Turn::Upright, 0.5, 0.96), None);
        assert_eq!(edge(Turn::Left, 0.06, 0.5), Some(Turn::Left));
        assert_eq!(edge(Turn::Left, 0.08, 0.5), None);
        assert_eq!(edge(Turn::Down, 0.5, 0.03), Some(Turn::Down));
        assert_eq!(edge(Turn::Right, 0.94, 0.5), Some(Turn::Right));
        assert_eq!(edge(Turn::Right, 0.5, 0.99), None);
    }
}
