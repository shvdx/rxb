use std::ffi::c_void;

use crate::common::{screen::picture::Picture, shape::Size};

const RGBA_PREMULTIPLIED: u32 = 1;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);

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
}

pub fn draw_bitmap(size: Size, draw: impl FnOnce(*mut c_void)) -> Picture {
    let (width, height) = size;
    assert!(width > 0);
    assert!(height > 0);

    let mut colors = vec![0; width * height * 4];
    let data = colors.as_mut_ptr().cast();

    let context = unsafe {
        let space = CGColorSpaceCreateDeviceRGB();
        let row = width * 4;
        let context = CGBitmapContextCreate(data, width, height, 8, row, space, RGBA_PREMULTIPLIED);

        CGColorSpaceRelease(space);

        context
    };
    assert!(!context.is_null());

    draw(context);
    unsafe { CGContextRelease(context) };

    Picture { size, colors }
}
