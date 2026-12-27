use std::{ffi::c_void, io, ptr};

use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_foundation::{NSSize, NSString};

use crate::{
    common::{
        button::{HOME, POWER},
        screen::{
            errands::Errand,
            picture::Picture,
            shell::{pixels, whole},
            toolbar::{Item, Tool},
        },
        shape::Rect,
    },
    ios::bitmap::draw_bitmap,
};

const POINTS: f64 = 100.0;
const WEIGHT: f64 = 0.23;
const SMOOTH: i32 = 3;

const TOOLS: [(Tool, &str); 5] = [
    (Tool::Button(HOME), "house"),
    (Tool::Button(POWER), "lock"),
    (Tool::Errand(Errand::Screenshot), "camera"),
    (Tool::Errand(Errand::Rotation), "rotate.right"),
    (Tool::Errand(Errand::Appearance), "circle.lefthalf.filled"),
];

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextSetInterpolationQuality(context: *mut c_void, quality: i32);
    fn CGContextDrawImage(context: *mut c_void, rect: Rect, image: *const c_void);
}

pub fn tools() -> io::Result<Vec<Item>> {
    let items = TOOLS.iter().map(|&(tool, name)| {
        Ok(Item {
            tool,
            icon: draw_symbol(name)?,
            icon_row: POINTS,
        })
    });

    items.collect()
}

fn draw_symbol(name: &str) -> io::Result<Picture> {
    autoreleasepool(|_| {
        let missing = || io::Error::other(format!("macOS has no symbol {name}"));
        let image = symbol_image(name).ok_or_else(missing)?;
        let area: NSSize = unsafe { msg_send![&*image, size] };
        let drawn = pixels_of(&image);

        if drawn.is_null() {
            return Err(missing());
        }

        let size = (area.width.ceil(), area.height.ceil());

        Ok(draw_bitmap(pixels(size), |context| unsafe {
            CGContextSetInterpolationQuality(context, SMOOTH);
            CGContextDrawImage(context, whole(size), drawn);
        }))
    })
}

fn symbol_image(name: &str) -> Option<Retained<AnyObject>> {
    let name = NSString::from_str(name);

    let image: Option<Retained<AnyObject>> = unsafe {
        msg_send![
            class!(NSImage),
            imageWithSystemSymbolName: &*name,
            accessibilityDescription: None::<&NSString>
        ]
    };
    let style: Option<Retained<AnyObject>> = unsafe {
        msg_send![
            class!(NSImageSymbolConfiguration),
            configurationWithPointSize: POINTS,
            weight: WEIGHT
        ]
    };

    unsafe { msg_send![&*image?, imageWithSymbolConfiguration: &*style?] }
}

fn pixels_of(image: &AnyObject) -> *const c_void {
    unsafe {
        msg_send![
            image,
            CGImageForProposedRect: ptr::null_mut::<c_void>(),
            context: None::<&AnyObject>,
            hints: None::<&AnyObject>
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_draws_every_symbol() {
        for item in tools().unwrap() {
            assert!(item.icon.colors.iter().any(|value| *value > 200));
        }
    }
}
