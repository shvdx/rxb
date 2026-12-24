use std::{
    ffi::{CString, c_char, c_void},
    io, mem,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

use objc2::{
    class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_foundation::{NSSize, NSString};

use crate::common::turn::Turn;

const RGBA_PREMULTIPLIED: u32 = 1;
const MEDIA_BOX: i32 = 0;
const BLEND_SOURCE_ATOP: i32 = 20;
const BLEND_DESTINATION_OVER: i32 = 21;
const BLEND_DESTINATION_OUT: i32 = 23;

const SMOOTH: i32 = 3;

const SYMBOL_WEIGHT: f64 = 0.23;

pub type Color = (u8, u8, u8);

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn has(&self, x: f64, y: f64) -> bool {
        let is_across = x >= self.x && x < self.x + self.width;
        let is_down = y >= self.y && y < self.y + self.height;

        is_across && is_down
    }

    pub fn grown(self, by: f64) -> Rect {
        Rect {
            x: self.x - by,
            y: self.y - by,
            width: self.width + 2.0 * by,
            height: self.height + 2.0 * by,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
struct Transform([f64; 6]);

#[repr(C)]
struct Buffer {
    data: *mut c_void,
    height: usize,
    width: usize,
    row_bytes: usize,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGColorCreateGenericGray(gray: f64, alpha: f64) -> *mut c_void;
    fn CGColorRelease(color: *mut c_void);

    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits: usize,
        row_bytes: usize,
        space: *mut c_void,
        info: u32,
    ) -> *mut c_void;
    fn CGContextRelease(context: *mut c_void);
    fn CGContextSaveGState(context: *mut c_void);
    fn CGContextRestoreGState(context: *mut c_void);

    fn CGContextConcatCTM(context: *mut c_void, transform: Transform);
    fn CGContextTranslateCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextScaleCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextClipToRect(context: *mut c_void, rect: Rect);
    fn CGContextSetBlendMode(context: *mut c_void, mode: i32);
    fn CGContextSetInterpolationQuality(context: *mut c_void, quality: i32);
    fn CGContextSetShadowWithColor(
        context: *mut c_void,
        offset: Size,
        blur: f64,
        color: *mut c_void,
    );
    fn CGContextBeginTransparencyLayer(context: *mut c_void, info: *const c_void);
    fn CGContextEndTransparencyLayer(context: *mut c_void);

    fn CGContextSetRGBFillColor(context: *mut c_void, r: f64, g: f64, b: f64, alpha: f64);
    fn CGContextFillRect(context: *mut c_void, rect: Rect);
    fn CGContextFillPath(context: *mut c_void);
    fn CGContextAddPath(context: *mut c_void, path: *const c_void);
    fn CGContextDrawImage(context: *mut c_void, rect: Rect, image: *const c_void);
    fn CGContextDrawPDFPage(context: *mut c_void, page: *mut c_void);

    fn CGPathCreateWithRoundedRect(
        rect: Rect,
        corner_width: f64,
        corner_height: f64,
        transform: *const c_void,
    ) -> *const c_void;
    fn CGPathRelease(path: *const c_void);

    fn CGDataProviderCreateWithFilename(name: *const c_char) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGPDFDocumentCreateWithProvider(provider: *mut c_void) -> *mut c_void;
    fn CGPDFDocumentRelease(document: *mut c_void);
    fn CGPDFDocumentGetPage(document: *mut c_void, number: usize) -> *mut c_void;
    fn CGPDFPageGetBoxRect(page: *mut c_void, kind: i32) -> Rect;

    fn CGImageGetWidth(image: *const c_void) -> usize;
    fn CGImageGetHeight(image: *const c_void) -> usize;
    fn CGImageRelease(image: *const c_void);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithDataProvider(
        provider: *mut c_void,
        options: *const c_void,
    ) -> *mut c_void;
    fn CGImageSourceCreateImageAtIndex(
        source: *mut c_void,
        index: usize,
        options: *const c_void,
    ) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImageUnpremultiplyData_RGBA8888(
        source: *const Buffer,
        target: *const Buffer,
        flags: u32,
    ) -> isize;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

enum Content {
    Pdf {
        document: *mut c_void,
        page: *mut c_void,
    },
    Image(*const c_void),
}

pub struct Artwork {
    content: Content,
    media: Rect,
}

impl Artwork {
    pub fn open(path: &Path) -> io::Result<Artwork> {
        let name = CString::new(path.as_os_str().as_bytes())?;
        let unreadable = || io::Error::other(format!("could not read {}", path.display()));

        let provider = unsafe { CGDataProviderCreateWithFilename(name.as_ptr()) };

        if provider.is_null() {
            return Err(unreadable());
        }

        let document = unsafe { CGPDFDocumentCreateWithProvider(provider) };
        unsafe { CGDataProviderRelease(provider) };

        if document.is_null() {
            return Err(unreadable());
        }

        let page = unsafe { CGPDFDocumentGetPage(document, 1) };

        if page.is_null() {
            unsafe { CGPDFDocumentRelease(document) };
            return Err(unreadable());
        }

        Ok(Artwork {
            content: Content::Pdf { document, page },
            media: unsafe { CGPDFPageGetBoxRect(page, MEDIA_BOX) },
        })
    }

    pub fn open_image(path: &Path) -> io::Result<Artwork> {
        let name = CString::new(path.as_os_str().as_bytes())?;
        let mut image = ptr::null();

        unsafe {
            let provider = CGDataProviderCreateWithFilename(name.as_ptr());

            if !provider.is_null() {
                let source = CGImageSourceCreateWithDataProvider(provider, ptr::null());
                CGDataProviderRelease(provider);

                if !source.is_null() {
                    image = CGImageSourceCreateImageAtIndex(source, 0, ptr::null());
                    CFRelease(source);
                }
            }
        }

        if image.is_null() {
            return Err(io::Error::other(format!(
                "could not read {}",
                path.display()
            )));
        }

        let (width, height) = unsafe { (CGImageGetWidth(image), CGImageGetHeight(image)) };

        Ok(Artwork {
            content: Content::Image(image),
            media: Rect {
                x: 0.0,
                y: 0.0,
                width: width as f64,
                height: height as f64,
            },
        })
    }

    pub fn size(&self) -> (f64, f64) {
        (self.media.width, self.media.height)
    }
}

impl Drop for Artwork {
    fn drop(&mut self) {
        match self.content {
            Content::Pdf { document, .. } => unsafe { CGPDFDocumentRelease(document) },
            Content::Image(image) => unsafe { CGImageRelease(image) },
        }
    }
}

pub struct Canvas {
    pixels: Vec<u8>,
    context: *mut c_void,
    width: usize,
    height: usize,
    top: f64,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> io::Result<Canvas> {
        assert!(width > 0);
        assert!(height > 0);

        let mut pixels = vec![0; width * height * 4];
        let data = pixels.as_mut_ptr().cast();

        let context = unsafe {
            let space = CGColorSpaceCreateDeviceRGB();
            let row = width * 4;
            let context =
                CGBitmapContextCreate(data, width, height, 8, row, space, RGBA_PREMULTIPLIED);

            CGColorSpaceRelease(space);
            context
        };

        if context.is_null() {
            return Err(io::Error::other(format!("can't draw {width}x{height}")));
        }

        Ok(Canvas {
            pixels,
            context,
            width,
            height,
            top: height as f64,
        })
    }

    fn flipped(&self, rect: Rect) -> Rect {
        Rect {
            y: self.top - rect.y - rect.height,
            ..rect
        }
    }

    pub fn turned(&mut self, turn: Turn, draw: impl FnOnce(&mut Canvas)) {
        let (width, height) = (self.width as f64, self.height as f64);
        let turning = match turn {
            Turn::Upright => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            Turn::Left => [0.0, 1.0, -1.0, 0.0, width, 0.0],
            Turn::Down => [-1.0, 0.0, 0.0, -1.0, width, height],
            Turn::Right => [0.0, -1.0, 1.0, 0.0, 0.0, height],
        };

        unsafe {
            CGContextSaveGState(self.context);
            CGContextConcatCTM(self.context, Transform(turning));
        }

        self.top = turn.size((width, height)).1;
        draw(self);
        self.top = height;

        unsafe { CGContextRestoreGState(self.context) };
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        let rect = self.flipped(rect);

        self.set_color(color, 1.0);
        unsafe { CGContextFillRect(self.context, rect) };
    }

    fn set_color(&mut self, (red, green, blue): Color, alpha: f64) {
        let part = |value: u8| f64::from(value) / 255.0;

        unsafe {
            CGContextSetRGBFillColor(self.context, part(red), part(green), part(blue), alpha);
        }
    }

    pub fn artwork(&mut self, artwork: &Artwork, rect: Rect) {
        let rect = self.flipped(rect);
        let media = artwork.media;

        let page = match artwork.content {
            Content::Pdf { page, .. } => page,
            Content::Image(image) => {
                unsafe {
                    CGContextSetInterpolationQuality(self.context, SMOOTH);
                    CGContextDrawImage(self.context, rect, image);
                }

                return;
            }
        };

        unsafe {
            CGContextSaveGState(self.context);
            CGContextClipToRect(self.context, rect);
            CGContextTranslateCTM(self.context, rect.x, rect.y);
            CGContextScaleCTM(
                self.context,
                rect.width / media.width,
                rect.height / media.height,
            );
            CGContextTranslateCTM(self.context, -media.x, -media.y);
            CGContextDrawPDFPage(self.context, page);
            CGContextRestoreGState(self.context);
        }
    }

    pub fn lit_artwork(&mut self, artwork: &Artwork, rect: Rect, light: f64) {
        unsafe { CGContextBeginTransparencyLayer(self.context, ptr::null()) };
        self.artwork(artwork, rect);

        self.set_color((255, 255, 255), light);
        let rect = self.flipped(rect);

        unsafe {
            CGContextSetBlendMode(self.context, BLEND_SOURCE_ATOP);
            CGContextFillRect(self.context, rect);
            CGContextEndTransparencyLayer(self.context);
        }
    }

    pub fn shadowed(&mut self, drop: f64, blur: f64, alpha: f64, draw: impl FnOnce(&mut Canvas)) {
        let offset = Size {
            width: 0.0,
            height: -drop,
        };

        unsafe {
            let color = CGColorCreateGenericGray(0.0, alpha);

            CGContextSaveGState(self.context);
            CGContextSetShadowWithColor(self.context, offset, blur, color);
            CGContextBeginTransparencyLayer(self.context, ptr::null());
            CGColorRelease(color);
        }

        draw(self);

        unsafe {
            CGContextEndTransparencyLayer(self.context);
            CGContextRestoreGState(self.context);
        }
    }

    pub fn pill(&mut self, rect: Rect, color: Color, alpha: f64) {
        assert!(rect.width >= rect.height);

        self.rounded(rect, rect.height / 2.0, color, alpha);
    }

    pub fn rounded(&mut self, rect: Rect, corner: f64, color: Color, alpha: f64) {
        assert!(rect.width > 0.0);
        assert!(rect.height > 0.0);

        let rect = self.flipped(rect);
        let corner = corner.min(rect.width / 2.0).min(rect.height / 2.0);

        self.set_color(color, alpha);

        unsafe {
            let path = CGPathCreateWithRoundedRect(rect, corner, corner, ptr::null());

            CGContextAddPath(self.context, path);
            CGContextFillPath(self.context);
            CGPathRelease(path);
        }
    }

    pub fn symbol(
        &mut self,
        name: &str,
        center: (f64, f64),
        size: f64,
        color: Color,
    ) -> io::Result<()> {
        assert!(size > 0.0);

        autoreleasepool(|_| {
            let Some((image, area)) = symbol_image(name, size) else {
                return Err(io::Error::other(format!("macOS has no symbol {name}")));
            };

            let rect = self.flipped(Rect {
                x: center.0 - area.width / 2.0,
                y: center.1 - area.height / 2.0,
                width: area.width,
                height: area.height,
            });

            unsafe {
                CGContextBeginTransparencyLayer(self.context, ptr::null());
                CGContextDrawImage(self.context, rect, image);
                CGContextSetBlendMode(self.context, BLEND_SOURCE_ATOP);
            }

            self.set_color(color, 1.0);

            unsafe {
                CGContextFillRect(self.context, rect);
                CGContextEndTransparencyLayer(self.context);
            }

            Ok(())
        })
    }

    pub fn cut_out(&mut self, artwork: &Artwork, rect: Rect) {
        unsafe {
            CGContextSaveGState(self.context);
            CGContextSetBlendMode(self.context, BLEND_DESTINATION_OUT);
        }

        self.artwork(artwork, rect);

        unsafe { CGContextRestoreGState(self.context) };
    }

    pub fn alpha(&self) -> Vec<u8> {
        let pixels = self.pixels.as_chunks::<4>().0;

        pixels.iter().map(|pixel| pixel[3]).collect()
    }

    pub fn fill_behind(&mut self, rect: Rect, color: Color) {
        let rect = self.flipped(rect);

        self.set_color(color, 1.0);

        unsafe {
            CGContextSaveGState(self.context);
            CGContextSetBlendMode(self.context, BLEND_DESTINATION_OVER);
            CGContextFillRect(self.context, rect);
            CGContextRestoreGState(self.context);
        }
    }

    pub fn cut_hole(&mut self, place: Rect, hole: Option<&[u8]>) {
        let (left, top) = (place.x as usize, place.y as usize);
        let (width, height) = (place.width as usize, place.height as usize);

        assert!(left + width <= self.width);
        assert!(top + height <= self.height);
        assert!(hole.is_none_or(|hole| hole.len() == width * height));

        for row in 0..height {
            let start = ((top + row) * self.width + left) * 4;
            let pixels = self.pixels[start..start + width * 4].as_chunks_mut::<4>().0;

            for (column, pixel) in pixels.iter_mut().enumerate() {
                let open = hole.map_or(u8::MAX, |hole| hole[row * width + column]);

                *pixel = pixel.map(|value| faded(value, u8::MAX - open));
            }
        }
    }

    pub fn into_pixels(mut self) -> io::Result<Vec<u8>> {
        let buffer = Buffer {
            data: self.pixels.as_mut_ptr().cast(),
            height: self.height,
            width: self.width,
            row_bytes: self.width * 4,
        };

        let status = unsafe { vImageUnpremultiplyData_RGBA8888(&buffer, &buffer, 0) };

        if status == 0 {
            Ok(mem::take(&mut self.pixels))
        } else {
            Err(io::Error::other(format!("vImage error {status}")))
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.context) };
    }
}

fn symbol_image(name: &str, size: f64) -> Option<(*const c_void, NSSize)> {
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
            configurationWithPointSize: size,
            weight: SYMBOL_WEIGHT
        ]
    };
    let image: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*image?, imageWithSymbolConfiguration: &*style?] };

    let image = image?;
    let area: NSSize = unsafe { msg_send![&*image, size] };
    let pixels: *const c_void = unsafe {
        msg_send![
            &*image,
            CGImageForProposedRect: ptr::null_mut::<c_void>(),
            context: None::<&AnyObject>,
            hints: None::<&AnyObject>
        ]
    };

    (!pixels.is_null()).then_some((pixels, area))
}

fn faded(value: u8, share: u8) -> u8 {
    ((u32::from(value) * u32::from(share) + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_drawing_lands_where_the_turn_says() {
        let place = Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 2.0,
        };

        for turn in [Turn::Upright, Turn::Left, Turn::Down, Turn::Right] {
            let mut canvas = Canvas::new(5, 4).unwrap();
            canvas.turned(turn, |canvas| canvas.fill(place, (9, 9, 9)));

            let drawn = turn.rect_in_window(place, (5.0, 4.0));
            let expected = (0..20).map(|at| {
                let (x, y) = (f64::from(at % 5), f64::from(at / 5));

                if drawn.has(x, y) { u8::MAX } else { 0 }
            });

            assert_eq!(canvas.alpha(), expected.collect::<Vec<_>>(), "{turn:?}");
        }
    }

    #[test]
    fn a_hole_is_clear_and_its_edge_is_solid() {
        let mut canvas = Canvas::new(4, 3).unwrap();
        let row = |x, width| Rect {
            x,
            y: 1.0,
            width,
            height: 1.0,
        };

        canvas.fill(row(0.0, 1.0), (0, 0, 0));
        canvas.fill_behind(row(0.0, 4.0), (10, 20, 30));
        canvas.cut_hole(row(1.0, 2.0), Some(&[0, 255]));

        let pixels = canvas.into_pixels().unwrap();
        let mut expected = [0; 48];
        expected[16..20].copy_from_slice(&[0, 0, 0, 255]);
        expected[20..24].copy_from_slice(&[10, 20, 30, 255]);
        expected[28..32].copy_from_slice(&[10, 20, 30, 255]);

        assert_eq!(pixels, expected);
    }

    #[test]
    fn a_hole_fades_at_its_edge() {
        assert_eq!(faded(200, 51), 40);
        assert_eq!(faded(255, 255), 255);
        assert_eq!(faded(255, 0), 0);
    }
}
