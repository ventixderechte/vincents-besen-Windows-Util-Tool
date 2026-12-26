//! Small pictures of files as Explorer shows them.
//!
//! By default Windows reads the files in an isolated process, not in this one:
//! <https://learn.microsoft.com/windows/win32/shell/building-thumbnail-providers>.

use super::com::Com;
use crate::Result;
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{E_FAIL, SIZE},
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
        },
        UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY},
    },
    core::{Error, HSTRING},
};

/// Larger ones are not requested, so more would be a mistake.
const MAX_EDGE: i32 = 1024;

pub struct Preview {
    pub width: u32,
    pub height: u32,
    /// Four bytes per pixel, the colors are already multiplied by the opacity.
    pub rgba: Vec<u8>,
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: the documentation of GetImage hands the bitmap over to the caller, who has to
        // free it. Nothing uses it afterwards.
        let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
    }
}

/// The picture of a file, at most `edge` pixels wide and high. Not for the UI thread, and never
/// for files that are only in the cloud, because Windows would download them.
///
/// # Errors
/// Fails if Windows has no picture for this kind of file or cannot read it.
pub fn load(path: &Path, edge: i32) -> Result<Preview> {
    let _com = Com::new()?;
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let item: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(&name, None) }?;
    let size = SIZE { cx: edge, cy: edge };
    // SAFETY: `item` is a valid interface on the thread that created it.
    let bitmap = Bitmap(unsafe { item.GetImage(size, SIIGBF_THUMBNAILONLY) }?);
    pixels(&bitmap)
}

fn pixels(bitmap: &Bitmap) -> Result<Preview> {
    let mut info = BITMAP::default();
    // SAFETY: the bitmap is alive and `info` has the size that is passed.
    let written = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0.0),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        )
    };
    let (width, height) = (info.bmWidth, info.bmHeight);
    if written == 0 || !(1..=MAX_EDGE).contains(&width) || !(1..=MAX_EDGE).contains(&height) {
        return Err(Error::new(E_FAIL, "the bitmap has an unexpected size").into());
    }
    let mut format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative: the first row is the top one.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: `data` has room for `height` rows of `width` pixels with four bytes, as `format`
    // says. The device context is released exactly once.
    let rows = unsafe {
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap.0,
            0,
            height as u32,
            Some(data.as_mut_ptr().cast()),
            &mut format,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        rows
    };
    if rows != height {
        return Err(Error::new(E_FAIL, "the bitmap could not be read").into());
    }
    // Pictures without any opacity information say zero everywhere.
    let opaque = data.chunks_exact(4).all(|pixel| pixel[3] == 0);
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        if opaque {
            pixel[3] = u8::MAX;
        }
    }
    Ok(Preview {
        width: width as u32,
        height: height as u32,
        rgba: data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    /// An uncompressed picture, twice as wide as high: red on the left, blue on the right.
    fn picture() -> Vec<u8> {
        let (width, height) = (200u32, 100u32);
        let size = width * height * 4;
        let mut data = b"BM".to_vec();
        for value in [54 + size, 0, 54, 40, width, height] {
            data.extend(value.to_le_bytes());
        }
        data.extend([1, 0, 32, 0]);
        for value in [0, size, 0, 0, 0, 0] {
            data.extend(value.to_le_bytes());
        }
        for _ in 0..height {
            for x in 0..width {
                data.extend(if x < width / 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        data
    }

    #[test]
    fn a_picture_keeps_its_shape_and_colors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bild.bmp");
        fs::write(&path, picture()).unwrap();
        let preview = load(&path, 64).unwrap();
        // Moving a duplicate needs the file for itself.
        let alone = fs::File::options().read(true).share_mode(0).open(&path);
        assert!(alone.is_ok(), "{alone:?}");
        assert_eq!((preview.width, preview.height), (64, 32));
        assert_eq!(preview.rgba.len(), 64 * 32 * 4);
        let pixel = |x: usize| &preview.rgba[(16 * 64 + x) * 4..][..4];
        assert!(pixel(8)[0] > 200 && pixel(8)[2] < 50 && pixel(8)[3] == 255);
        assert!(pixel(56)[2] > 200 && pixel(56)[0] < 50);
    }

    #[test]
    fn a_file_without_a_picture_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let broken = dir.path().join("kaputt.jpg");
        fs::write(&broken, b"no picture").unwrap();
        assert!(load(&broken, 64).is_err());
        assert!(load(&dir.path().join("fehlt.jpg"), 64).is_err());
    }
}
