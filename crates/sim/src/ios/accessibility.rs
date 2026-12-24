use std::{
    ffi::CStr,
    io, ptr,
    sync::{Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};

use block2::RcBlock;
use objc2::{
    AnyThread, ClassType, DefinedClass, Message, define_class, ffi, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, AnyProtocol, Bool, NSObject},
};
use objc2_foundation::{NSPoint, NSRect, NSString, NSUUID};

use crate::{
    common::{
        shape::{Point, Rect},
        turn::Turn,
    },
    ios::{
        elements::{Element, Reading},
        objc::{Object, caught, description, items, load, new_queue},
    },
};

const TRANSLATION: &CStr = c"/System/Library/PrivateFrameworks/\
    AccessibilityPlatformTranslation.framework/AccessibilityPlatformTranslation";

const ANSWER_WAIT_MAX: Duration = Duration::from_secs(3);
const READ_WAIT_MAX: Duration = Duration::from_secs(8);
const FRONT_WAIT_MAX: Duration = Duration::from_secs(3);

const NEXT_READ: Duration = Duration::from_millis(100);

const DEPTH_MAX: usize = 64;
const ELEMENTS_MAX: usize = 2000;
const LOOKS_MAX: usize = 400;

struct Courier {
    device: Object,
    queue: *mut AnyObject,
    deadline: Mutex<Instant>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Courier]
    #[name = "RxbSimAccessibilityBridge"]
    struct Bridge;

    impl Bridge {
        #[unsafe(method_id(accessibilityTranslationDelegateBridgeCallbackWithToken:))]
        fn callback(&self, _token: *mut AnyObject) -> Object {
            let bridge = self.retain();
            let deliver = RcBlock::new(move |request: *mut AnyObject| -> *mut AnyObject {
                Retained::autorelease_return(bridge.ivars().answer(request))
            });

            let block: *mut AnyObject = RcBlock::as_ptr(&deliver).cast();
            let block = unsafe { Retained::retain(block) };

            block.expect("a block is an object")
        }

        #[unsafe(method(accessibilityTranslationConvertPlatformFrameToSystem:withToken:))]
        fn frame(&self, frame: NSRect, _token: *mut AnyObject) -> NSRect {
            frame
        }

        #[unsafe(method(accessibilityTranslationRootParentWithToken:))]
        fn parent(&self, _token: *mut AnyObject) -> *mut AnyObject {
            ptr::null_mut()
        }
    }
);

struct Answer(Object);

unsafe impl Send for Answer {}

pub struct Reader {
    translator: Object,
    bridge: Retained<Bridge>,
}

#[derive(Clone, Copy)]
enum Text {
    Role,
    Subrole,
    Label,
    Value,
    Id,
}

impl Courier {
    fn deadline(&self) -> MutexGuard<'_, Instant> {
        self.deadline.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn answer(&self, request: *mut AnyObject) -> Object {
        let left = self.deadline().saturating_duration_since(Instant::now());
        let (sender, answers) = mpsc::channel();

        if left.is_zero() {
            return empty_answer();
        }

        let done = RcBlock::new(move |answer: *mut AnyObject| {
            if let Some(answer) = unsafe { Retained::retain(answer) } {
                let _ = sender.send(Answer(answer));
            }
        });
        let () = unsafe {
            msg_send![
                &*self.device,
                sendAccessibilityRequestAsync: request,
                completionQueue: self.queue,
                completionHandler: &*done
            ]
        };
        drop(done);

        match answers.recv_timeout(left.min(ANSWER_WAIT_MAX)) {
            Ok(Answer(answer)) => answer,
            Err(_) => empty_answer(),
        }
    }
}

impl Reader {
    pub fn connect(device: &Object) -> io::Result<Reader> {
        load(TRANSLATION)?;

        caught(|| {
            let translator: Object = unsafe { msg_send![class(c"AXPTranslator")?, sharedInstance] };
            class(c"AXPTranslatorResponse")?;

            let Some(helper) = AnyProtocol::get(c"AXPTranslationTokenDelegateHelper") else {
                return Err(io::Error::other(
                    "this macOS can't read a simulator's screen",
                ));
            };

            let bridge_class = ptr::from_ref(Bridge::class()).cast_mut();
            unsafe { ffi::class_addProtocol(bridge_class, helper) };

            let bridge = Bridge::alloc().set_ivars(Courier {
                device: device.clone(),
                queue: new_queue(c"rxb.sim.accessibility")?,
                deadline: Mutex::new(Instant::now()),
            });
            let bridge: Retained<Bridge> = unsafe { msg_send![super(bridge), init] };

            unsafe {
                let () = msg_send![&*translator, setSupportsDelegateTokens: Bool::YES];
                let () = msg_send![&*translator, setAccessibilityEnabled: Bool::YES];
                let () = msg_send![&*translator, setBridgeTokenDelegate: &*bridge];
            }

            Ok(Reader { translator, bridge })
        })
    }

    pub fn read(&self) -> io::Result<Reading> {
        self.within_time(|| {
            let token = NSUUID::new().UUIDString();
            let front = self.front_app(&token)?;

            let Some(app) = self.element_of(&front) else {
                return Err(io::Error::other(
                    "the simulator doesn't describe its screen",
                ));
            };

            let area = described(&app).area;

            Ok(Reading {
                app: text(&app, Text::Label),
                size: (area.width, area.height),
                elements: elements_of(&app, &token),
            })
        })
    }

    pub fn look_into_groups(&self, reading: &mut Reading, turn: Turn) -> io::Result<()> {
        let size = reading.size;
        let mut looks = 0;

        self.within_time(|| {
            let token = NSUUID::new().UUIDString();
            let mut index = 0;

            while index < reading.elements.len() {
                let mut found: Vec<Element> = Vec::new();
                let points = reading.empty_group_points(index);

                for at in points {
                    let is_known = found.iter().any(|element| element.area.has(at.x, at.y));

                    if is_known || looks >= LOOKS_MAX {
                        continue;
                    }

                    looks += 1;
                    let element = self.element_at(turn.point_on_phone(at, size), &token);
                    found.extend(element.filter(|element| reading.is_missing(element, at)));
                }

                let next = index + 1;
                index = next + found.len();
                reading.elements.splice(next..next, found);
            }

            Ok(())
        })
    }

    fn within_time<T>(&self, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let deadline = Instant::now() + READ_WAIT_MAX;
        *self.bridge.ivars().deadline() = deadline;

        let result = caught(read)?;

        if Instant::now() >= deadline {
            return Err(io::Error::other(
                "the simulator is too busy to read its screen",
            ));
        }

        Ok(result)
    }

    fn element_of(&self, translation: &AnyObject) -> Option<Object> {
        unsafe { msg_send![&*self.translator, macPlatformElementFromTranslation: translation] }
    }

    fn element_at(&self, at: Point, token: &NSString) -> Option<Element> {
        let at = NSPoint { x: at.x, y: at.y };
        let found: Option<Object> = unsafe {
            msg_send![
                &*self.translator,
                objectAtPoint: at,
                displayId: 0u32,
                bridgeDelegateToken: token
            ]
        };

        let found = found?;
        let () = unsafe { msg_send![&*found, setBridgeDelegateToken: token] };

        Some(described(&*self.element_of(&found)?))
    }

    fn front_app(&self, token: &NSString) -> io::Result<Object> {
        let started = Instant::now();

        while started.elapsed() < FRONT_WAIT_MAX {
            let front: Option<Object> = unsafe {
                msg_send![
                    &*self.translator,
                    frontmostApplicationWithDisplayId: 0u32,
                    bridgeDelegateToken: token
                ]
            };

            if let Some(front) = front {
                let () = unsafe { msg_send![&*front, setBridgeDelegateToken: token] };
                return Ok(front);
            }

            thread::sleep(NEXT_READ);
        }

        Err(io::Error::other(
            "the simulator doesn't say which app is in front, it may still be starting",
        ))
    }
}

fn elements_of(app: &Object, token: &NSString) -> Vec<Element> {
    let mut waiting = vec![(app.clone(), 0)];
    let mut elements = Vec::new();

    while let Some((element, depth)) = waiting.pop() {
        let key = NSString::from_str("translation");
        let translation: Option<Object> = unsafe { msg_send![&*element, valueForKey: &*key] };

        if let Some(translation) = translation {
            let () = unsafe { msg_send![&*translation, setBridgeDelegateToken: token] };
        }

        if depth > 0 {
            elements.push(Element {
                depth,
                ..described(&element)
            });
        }

        if depth == DEPTH_MAX || elements.len() + waiting.len() >= ELEMENTS_MAX {
            continue;
        }

        let children: Option<Object> = unsafe { msg_send![&*element, accessibilityChildren] };
        let children = children
            .map(|children| items(&children))
            .unwrap_or_default();

        waiting.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
    }

    elements
}

fn described(element: &AnyObject) -> Element {
    let frame: NSRect = unsafe { msg_send![element, accessibilityFrame] };
    let tap_at: NSPoint = unsafe { msg_send![element, accessibilityActivationPoint] };

    let is_enabled: Bool = unsafe { msg_send![element, isAccessibilityEnabled] };
    let is_selected: Bool = unsafe { msg_send![element, isAccessibilitySelected] };

    Element {
        depth: 0,
        role: role_name(&text(element, Text::Role), &text(element, Text::Subrole)),
        label: text(element, Text::Label),
        value: text(element, Text::Value),
        id: text(element, Text::Id),

        area: Rect {
            x: frame.origin.x,
            y: frame.origin.y,
            width: frame.size.width,
            height: frame.size.height,
        },
        tap_at: Point {
            x: tap_at.x,
            y: tap_at.y,
        },
        is_enabled: is_enabled.as_bool(),
        is_selected: is_selected.as_bool(),
    }
}

fn text(element: &AnyObject, what: Text) -> String {
    let text: Option<Object> = unsafe {
        match what {
            Text::Role => msg_send![element, accessibilityRole],
            Text::Subrole => msg_send![element, accessibilitySubrole],
            Text::Label => msg_send![element, accessibilityLabel],
            Text::Value => msg_send![element, accessibilityValue],
            Text::Id => msg_send![element, accessibilityIdentifier],
        }
    };

    text.map(|text| description(&text)).unwrap_or_default()
}

fn role_name(role: &str, subrole: &str) -> String {
    match (role, subrole) {
        (_, "AXSwitch") => "switch".to_owned(),
        ("AXStaticText", _) => "text".to_owned(),
        ("AXGenericElement", _) => "element".to_owned(),
        ("AXTextField" | "AXTextArea" | "AXSecureTextField", _) => "field".to_owned(),
        _ => role.trim_start_matches("AX").to_lowercase(),
    }
}

fn empty_answer() -> Object {
    let response = AnyClass::get(c"AXPTranslatorResponse");

    unsafe { msg_send![response.expect("loaded in connect"), emptyResponse] }
}

fn class(name: &CStr) -> io::Result<&'static AnyClass> {
    AnyClass::get(name).ok_or_else(|| {
        let name = name.to_string_lossy();
        io::Error::other(format!("this macOS has no {name}"))
    })
}
