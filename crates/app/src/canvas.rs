use std::ptr::null_mut;
use tiny_skia::IntRect;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    GdiFlush, HBITMAP, HDC, HGDIOBJ, SelectObject,
};

/// Pixels that Windows can show, kept between frames.
pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
    size: (u32, u32),
}

impl Canvas {
    pub fn new((width, height): (u32, u32)) -> Option<Canvas> {
        if width == 0 || height == 0 || width.checked_mul(height)?.checked_mul(4)? > i32::MAX as u32 {
            return None;
        }
        // SAFETY: what is made here is given back in `drop`, or here when a part fails.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Negative for rows from top to bottom.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            if before.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Canvas { dc, bitmap, before, bits: bits.cast(), size: (width, height) })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the bitmap was made with this many pixels of four bytes and lives as long as
        // `self`; nothing is left in GDI's queue for it.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.size.0 as usize * self.size.1 as usize * 4)
        }
    }

    /// `picture` belongs to `part`, which lies inside.
    pub fn put(&mut self, part: IntRect, picture: &tiny_skia::Pixmap) {
        let all = self.size.0 as usize * 4;
        let (x, row) = (part.x() as usize * 4, part.width() as usize * 4);
        for (to, from) in self.pixels().chunks_exact_mut(all).skip(part.y() as usize).zip(picture.data().chunks_exact(row)) {
            let Some(to) = to.get_mut(x..x + row) else { return };
            for (to, from) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                *to = [from[2], from[1], from[0], from[3]];
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new` and given back once.
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
