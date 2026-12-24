//! Windows image paste, invoked only for an explicit composer paste action.
//! Never observes clipboard changes, changes its contents, or moves focus.
use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
};
use windows_sys::Win32::System::{
    DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW,
    },
    Memory::{GlobalLock, GlobalSize, GlobalUnlock},
};

const MAX_BYTES: usize = 256 * 1024 * 1024;
const MAX_EDGE: u32 = 16_384;
const MAX_PIXELS: u64 = 64 * 1024 * 1024;
const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;

struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: this guard is created only after OpenClipboard succeeds.
        unsafe { CloseClipboard() };
    }
}

/// Copies a single explicitly pasted image to a unique PNG in the caller's
/// host/thread-scoped draft directory. `None` leaves normal text paste intact.
/// The caller owns attachment lifetime/cleanup and must not call this on focus,
/// Win+V opening, a timer, or a clipboard-change notification.
pub fn paste_image(directory: &Path) -> Result<Option<PathBuf>, String> {
    let Some((png, data)) = snapshot()? else {
        return Ok(None);
    };
    // The OS clipboard is already closed before decoding or disk access.
    let image = if png {
        decode_png(&data)?
    } else {
        decode_dib(&data)?
    };
    let mut encoded = Cursor::new(Vec::new());
    image
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|e| format!("Không mã hóa được ảnh dán: {e}"))?;
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let path = directory.join(format!("codex-clipboard-{}.png", uuid::Uuid::new_v4()));
    // Never remove a pre-existing path if create_new fails (even on collision).
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("Không tạo được tệp ảnh dán: {e}"))?;
    let result = (|| {
        file.write_all(encoded.get_ref())?;
        file.sync_all()
    })();
    if let Err(error) = result {
        // Only this invocation's UUID path can be removed.
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(format!("Không lưu được ảnh dán: {error}"));
    }
    Ok(Some(path))
}

/// The files and folders that were copied, if it was those.
pub fn copied_files() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Shell::DragQueryFileW;
    const CF_HDROP: u32 = 15;
    // SAFETY: read-only access, only inside this explicit paste.
    if unsafe { IsClipboardFormatAvailable(CF_HDROP) } == 0
        || unsafe { OpenClipboard(std::ptr::null_mut()) } == 0
    {
        return vec![];
    }
    let _clipboard = Clipboard;
    // SAFETY: the clipboard stays open and owns the handle throughout.
    unsafe {
        let drop = GetClipboardData(CF_HDROP);
        if drop.is_null() {
            return vec![];
        }
        let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
        (0..count.min(64))
            .map(|at| {
                let length = DragQueryFileW(drop, at, std::ptr::null_mut(), 0);
                let mut name = vec![0u16; length as usize + 1];
                let length = DragQueryFileW(drop, at, name.as_mut_ptr(), length + 1);
                std::ffi::OsString::from_wide(&name[..length as usize]).into()
            })
            .collect()
    }
}

fn snapshot() -> Result<Option<(bool, Vec<u8>)>, String> {
    // Brief contention with the Snipping Tool/history owner is normal. Retry
    // only inside this explicit paste invocation, for at most 32 ms.
    let mut opened = false;
    for attempt in 0..5 {
        // SAFETY: NULL is permitted for read-only clipboard access.
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            opened = true;
            break;
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
    }
    if !opened {
        return Err("Clipboard đang bận. Hãy dán lại.".into());
    }
    let _clipboard = Clipboard;
    let png_name: Vec<u16> = "PNG\0".encode_utf16().collect();
    // SAFETY: NUL-terminated UTF-16 and a successfully opened clipboard.
    let png = unsafe { RegisterClipboardFormatW(png_name.as_ptr()) };
    let format = [png, CF_DIBV5, CF_DIB]
        .into_iter()
        .find(|format| *format != 0 && unsafe { IsClipboardFormatAvailable(*format) } != 0);
    let Some(format) = format else {
        return Ok(None);
    };
    // SAFETY: image formats here contain an HGLOBAL owned by the clipboard.
    // It stays open throughout size/lock/copy/unlock; we never free that handle.
    unsafe {
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return Err("Không đọc được ảnh trong clipboard".into());
        }
        let size = GlobalSize(handle);
        if size == 0 || size > MAX_BYTES {
            return Err("Ảnh dán rỗng hoặc vượt giới hạn 256 MiB".into());
        }
        let pointer = GlobalLock(handle);
        if pointer.is_null() {
            return Err("Không khóa được dữ liệu ảnh dán".into());
        }
        // Allocation is bounded before touching untrusted clipboard bytes.
        let mut bytes = Vec::new();
        if bytes.try_reserve_exact(size).is_err() {
            GlobalUnlock(handle);
            return Err("Không đủ bộ nhớ để đọc ảnh dán".into());
        }
        bytes.extend_from_slice(std::slice::from_raw_parts(pointer.cast::<u8>(), size));
        GlobalUnlock(handle);
        Ok(Some((format == png, bytes)))
    }
}

fn dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0
        || height == 0
        || width > MAX_EDGE
        || height > MAX_EDGE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err("Kích thước ảnh dán không hợp lệ hoặc quá lớn".into());
    }
    Ok(())
}

fn decode_png(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_BYTES as u64);
    reader.limits(limits);
    // Validate area before decompression, not only each edge independently.
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(|e| format!("PNG trong clipboard không hợp lệ: {e}"))?;
    dimensions(width, height)?;
    reader
        .decode()
        .map_err(|e| format!("Không giải mã được ảnh PNG: {e}"))
}

fn word(bytes: &[u8], offset: usize) -> Result<u16, String> {
    bytes
        .get(offset..offset + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| "Dữ liệu DIB bị cắt".into())
}
fn dword(bytes: &[u8], offset: usize) -> Result<u32, String> {
    bytes
        .get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| "Dữ liệu DIB bị cắt".into())
}
fn channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 255;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    ((u64::from((pixel & mask) >> shift) * 255 + u64::from(max) / 2) / u64::from(max)) as u8
}

/// Uncompressed 24/32-bit RGB and 16/32-bit bitfield DIBs cover Windows
/// screenshots and common editors. RLE/JPEG/embedded profiles are rejected.
fn decode_dib(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let header = dword(bytes, 0)? as usize;
    if !matches!(header, 40 | 52 | 56 | 108 | 124) || bytes.len() < header {
        return Err("Header ảnh DIB không được hỗ trợ".into());
    }
    let width = dword(bytes, 4)? as i32;
    let height = dword(bytes, 8)? as i32;
    if width <= 0 || height == i32::MIN || height == 0 || word(bytes, 12)? != 1 {
        return Err("Kích thước/planes DIB không hợp lệ".into());
    }
    let h = height.unsigned_abs();
    dimensions(width as u32, h)?;
    let bpp = word(bytes, 14)?;
    let compression = dword(bytes, 16)?;
    if !matches!((compression, bpp), (0, 24 | 32) | (3 | 6, 16 | 32)) {
        return Err("Định dạng DIB nén hoặc độ sâu màu không được hỗ trợ".into());
    }
    // Packed clipboard DIBs put optional masks/color table before pixel data.
    let mask_bytes = if header == 40 && matches!(compression, 3 | 6) {
        if compression == 6 { 16 } else { 12 }
    } else {
        0
    };
    let masks = if matches!(compression, 3 | 6) {
        if header == 52 && compression == 6 {
            return Err("DIB thiếu alpha mask".into());
        }
        let alpha = if header >= 56 || mask_bytes == 16 {
            dword(bytes, 52)?
        } else {
            0
        };
        [
            dword(bytes, 40)?,
            dword(bytes, 44)?,
            dword(bytes, 48)?,
            alpha,
        ]
    } else {
        [0x00ff0000, 0x0000ff00, 0x000000ff, 0]
    };
    let valid_mask = |mask: u32| {
        let shifted = mask.checked_shr(mask.trailing_zeros()).unwrap_or(0);
        shifted != 0 && shifted & shifted.wrapping_add(1) == 0
    };
    if masks[..3].iter().any(|&m| !valid_mask(m))
        || masks[3] != 0 && !valid_mask(masks[3])
        || masks.iter().any(|m| bpp == 16 && m & 0xffff0000 != 0)
        || (0..4).any(|i| (i + 1..4).any(|j| masks[i] & masks[j] != 0))
    {
        return Err("Mặt nạ màu DIB không hợp lệ".into());
    }
    let colors = dword(bytes, 32)? as usize;
    let offset = header
        .checked_add(mask_bytes)
        .and_then(|n| n.checked_add(colors.checked_mul(4)?))
        .ok_or("DIB vượt giới hạn dữ liệu")?;
    let stride = (width as usize * bpp as usize).div_ceil(32) * 4;
    let end = stride
        .checked_mul(h as usize)
        .and_then(|size| offset.checked_add(size))
        .ok_or("DIB vượt giới hạn dữ liệu")?;
    if end > bytes.len() {
        return Err("Dữ liệu pixel DIB bị cắt".into());
    }
    // Clipboard V5 profiles can follow the pixels; never interpret profile
    // bytes as pixels when a producer supplies an unsupported packed layout.
    if header == 124 && (dword(bytes, 112)? != 0 || dword(bytes, 116)? != 0) {
        return Err("DIB chứa color profile chưa được hỗ trợ; hãy dán PNG".into());
    }
    let mut rgba = image::RgbaImage::new(width as u32, h);
    let size = bpp as usize / 8;
    for y in 0..h {
        let source_y = if height > 0 { h - y - 1 } else { y };
        let row = offset + source_y as usize * stride;
        for x in 0..width as u32 {
            let pixel_offset = row + x as usize * size;
            let mut pixel = 0u32;
            for i in 0..size {
                pixel |= u32::from(bytes[pixel_offset + i]) << (i * 8);
            }
            rgba.put_pixel(x, y, image::Rgba(masks.map(|m| channel(pixel, m))));
        }
    }
    Ok(image::DynamicImage::ImageRgba8(rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dib(width: i32, height: i32, bpp: u16, header: usize, compression: u32) -> Vec<u8> {
        let stride = (width as usize * bpp as usize).div_ceil(32) * 4;
        let mut data = vec![0; header + stride * height.unsigned_abs() as usize];
        data[0..4].copy_from_slice(&(header as u32).to_le_bytes());
        data[4..8].copy_from_slice(&width.to_le_bytes());
        data[8..12].copy_from_slice(&height.to_le_bytes());
        data[12..14].copy_from_slice(&1u16.to_le_bytes());
        data[14..16].copy_from_slice(&bpp.to_le_bytes());
        data[16..20].copy_from_slice(&compression.to_le_bytes());
        data
    }

    #[test]
    fn full_hd_screenshot_preserves_dimensions_and_opaque_rgb() {
        let mut data = dib(1920, 1080, 32, 40, 0);
        data[40..44].copy_from_slice(&[7, 20, 240, 0]);
        let image = decode_dib(&data).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (1920, 1080));
        assert_eq!(image.get_pixel(0, 1079).0, [240, 20, 7, 255]);
    }

    #[test]
    fn top_down_v5_alpha_and_padded_rgb_rows() {
        let mut data = dib(1, -2, 32, 124, 3);
        for (offset, mask) in [
            (40, 0xff0000u32),
            (44, 0xff00),
            (48, 0xff),
            (52, 0xff000000),
        ] {
            data[offset..offset + 4].copy_from_slice(&mask.to_le_bytes());
        }
        data[124..128].copy_from_slice(&[3, 2, 1, 128]);
        assert_eq!(
            decode_dib(&data).unwrap().into_rgba8().get_pixel(0, 0).0,
            [1, 2, 3, 128]
        );
        let mut data = dib(1, 2, 24, 40, 0);
        data[44..47].copy_from_slice(&[9, 8, 7]);
        assert_eq!(
            decode_dib(&data).unwrap().into_rgb8().get_pixel(0, 0).0,
            [7, 8, 9]
        );
    }

    #[test]
    fn rejects_truncation_dimensions_masks_and_compression() {
        let data = dib(2, 2, 32, 40, 0);
        assert!(decode_dib(&data[..data.len() - 1]).is_err());
        let mut data = data;
        data[4..8].copy_from_slice(&i32::MAX.to_le_bytes());
        assert!(decode_dib(&data).is_err());
        let data = dib(1, 1, 32, 124, 3);
        assert!(decode_dib(&data).is_err());
        let data = dib(1, 1, 24, 40, 1);
        assert!(decode_dib(&data).is_err());
    }

    #[test]
    fn png_round_trip_without_clipboard_access() {
        let image = image::DynamicImage::new_rgba8(1920, 1080);
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let decoded = decode_png(png.get_ref()).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1920, 1080));
        assert!(decode_png(b"not PNG").is_err());
    }
}
