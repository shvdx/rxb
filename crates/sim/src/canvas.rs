use std::{
    ffi::{CString, c_char, c_void},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

use objc2_foundation::NSString;

const RGBA_PREMULTIPLIED: u32 = 1;
const MEDIA_BOX: i32 = 0;
const BLEND_SOURCE_ATOP: i32 = 20;
const BLEND_DESTINATION_OVER: i32 = 21;

const FONT_REGULAR: u32 = 2;
const FONT_BOLD: u32 = 3;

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
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
struct Buffer {
    data: *mut c_void,
    height: usize,
    width: usize,
    row_bytes: usize,
}

#[repr(C)]
struct Callbacks {
    _private: [u8; 0],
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

    fn CGContextTranslateCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextScaleCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextClipToRect(context: *mut c_void, rect: Rect);
    fn CGContextSetBlendMode(context: *mut c_void, mode: i32);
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
    fn CGContextFillEllipseInRect(context: *mut c_void, rect: Rect);
    fn CGContextSetTextPosition(context: *mut c_void, x: f64, y: f64);
    fn CGContextDrawPDFPage(context: *mut c_void, page: *mut c_void);

    fn CGDataProviderCreateWithFilename(name: *const c_char) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGPDFDocumentCreateWithProvider(provider: *mut c_void) -> *mut c_void;
    fn CGPDFDocumentRelease(document: *mut c_void);
    fn CGPDFDocumentGetPage(document: *mut c_void, number: usize) -> *mut c_void;
    fn CGPDFPageGetBoxRect(page: *mut c_void, kind: i32) -> Rect;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Callbacks;
    static kCFTypeDictionaryValueCallBacks: Callbacks;
    static kCFBooleanTrue: *const c_void;

    fn CFRelease(object: *const c_void);
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        count: isize,
        key_callbacks: *const Callbacks,
        value_callbacks: *const Callbacks,
    ) -> *const c_void;
    fn CFAttributedStringCreate(
        allocator: *const c_void,
        text: *const NSString,
        attributes: *const c_void,
    ) -> *const c_void;
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: *const c_void;
    static kCTForegroundColorFromContextAttributeName: *const c_void;

    fn CTFontCreateUIFontForLanguage(
        kind: u32,
        size: f64,
        language: *const c_void,
    ) -> *const c_void;
    fn CTLineCreateWithAttributedString(text: *const c_void) -> *const c_void;
    fn CTLineGetTypographicBounds(
        line: *const c_void,
        ascent: *mut f64,
        descent: *mut f64,
        leading: *mut f64,
    ) -> f64;
    fn CTLineDraw(line: *const c_void, context: *mut c_void);
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImageUnpremultiplyData_RGBA8888(
        source: *const Buffer,
        target: *const Buffer,
        flags: u32,
    ) -> isize;
}

pub struct Artwork {
    document: *mut c_void,
    page: *mut c_void,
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
            document,
            page,
            media: unsafe { CGPDFPageGetBoxRect(page, MEDIA_BOX) },
        })
    }

    pub fn size(&self) -> (f64, f64) {
        (self.media.width, self.media.height)
    }
}

impl Drop for Artwork {
    fn drop(&mut self) {
        unsafe { CGPDFDocumentRelease(self.document) };
    }
}

pub struct Text {
    line: *const c_void,
    pub width: f64,
    height: f64,
    descent: f64,
}

impl Text {
    pub fn new(text: &str, size: f64, is_bold: bool) -> io::Result<Text> {
        let kind = if is_bold { FONT_BOLD } else { FONT_REGULAR };
        let text = NSString::from_str(text);

        let line = unsafe {
            let font = CTFontCreateUIFontForLanguage(kind, size, ptr::null());

            if font.is_null() {
                return Err(io::Error::other("macOS has no system font"));
            }

            let keys = [
                kCTFontAttributeName,
                kCTForegroundColorFromContextAttributeName,
            ];
            let values = [font, kCFBooleanTrue];
            let attributes = CFDictionaryCreate(
                ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                2,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            );

            let styled = CFAttributedStringCreate(ptr::null(), &*text, attributes);
            let line = CTLineCreateWithAttributedString(styled);

            CFRelease(styled);
            CFRelease(attributes);
            CFRelease(font);

            line
        };

        let (mut ascent, mut descent) = (0.0, 0.0);
        let width =
            unsafe { CTLineGetTypographicBounds(line, &mut ascent, &mut descent, ptr::null_mut()) };

        Ok(Text {
            line,
            width,
            height: ascent + descent,
            descent,
        })
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        unsafe { CFRelease(self.line) };
    }
}

pub struct Canvas {
    pixels: Vec<u8>,
    context: *mut c_void,
    width: usize,
    height: usize,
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
        })
    }

    fn flipped(&self, rect: Rect) -> Rect {
        Rect {
            y: self.height as f64 - rect.y - rect.height,
            ..rect
        }
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        let rect = self.flipped(rect);

        self.set_color(color, 1.0);
        unsafe { CGContextFillRect(self.context, rect) };
    }

    pub fn dot(&mut self, rect: Rect, color: Color) {
        let rect = self.flipped(rect);

        self.set_color(color, 1.0);
        unsafe { CGContextFillEllipseInRect(self.context, rect) };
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
            CGContextDrawPDFPage(self.context, artwork.page);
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

    pub fn text(&mut self, text: &Text, x: f64, center_y: f64, color: Color) {
        let bottom = self.height as f64 - center_y - text.height / 2.0;

        self.set_color(color, 1.0);

        unsafe {
            CGContextSetTextPosition(self.context, x, bottom + text.descent);
            CTLineDraw(text.line, self.context);
        }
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
            Ok(std::mem::take(&mut self.pixels))
        } else {
            Err(io::Error::other(format!("vImage error {status}")))
        }
    }
}

fn faded(value: u8, share: u8) -> u8 {
    ((u32::from(value) * u32::from(share) + 127) / 255) as u8
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.context) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
