use std::{
    ffi::{CString, c_char, c_void},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
};

use crate::{
    common::{
        screen::{picture::Picture, shell::pixels},
        shape::Rect,
    },
    ios::bitmap::draw_bitmap,
};

const MEDIA_BOX: i32 = 0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGContextTranslateCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextScaleCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextDrawPDFPage(context: *mut c_void, page: *mut c_void);

    fn CGDataProviderCreateWithFilename(name: *const c_char) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGPDFDocumentCreateWithProvider(provider: *mut c_void) -> *mut c_void;
    fn CGPDFDocumentRelease(document: *mut c_void);
    fn CGPDFDocumentGetPage(document: *mut c_void, number: usize) -> *mut c_void;
    fn CGPDFPageGetBoxRect(page: *mut c_void, kind: i32) -> Rect;
}

pub struct Pdf {
    document: *mut c_void,
    page: *mut c_void,
    media: Rect,
}

impl Pdf {
    pub fn open(path: &Path) -> io::Result<Pdf> {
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

        Ok(Pdf {
            document,
            page,
            media: unsafe { CGPDFPageGetBoxRect(page, MEDIA_BOX) },
        })
    }

    pub fn size(&self) -> (f64, f64) {
        (self.media.width, self.media.height)
    }

    pub fn draw(&self, (width, height): (f64, f64)) -> Picture {
        let media = self.media;
        let (across, down) = (width / media.width, height / media.height);

        draw_bitmap(pixels((width, height)), |context| unsafe {
            CGContextScaleCTM(context, across, down);
            CGContextTranslateCTM(context, -media.x, -media.y);
            CGContextDrawPDFPage(context, self.page);
        })
    }
}

impl Drop for Pdf {
    fn drop(&mut self) {
        unsafe { CGPDFDocumentRelease(self.document) };
    }
}
