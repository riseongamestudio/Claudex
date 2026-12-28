//! Desktop-only thumbnails from the original, catalog-bound user record.
//! The coordinate is Row metadata's `source_pos`, never a public media RPC pos.
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use serde_json::Value;
use std::io::{Cursor, Read, Seek, SeekFrom};

const MAX_ENCODED: usize = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_DECODED: u64 = 128 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;

/// Run on a background thread. Reads one complete record and only decodes the
/// selected inline image; no history scan, URL fetch, or disk write is needed.
pub fn decode(
    thread: &str,
    offset: u64,
    index: usize,
    edge: u32,
    tile: bool,
) -> Result<RgbaImage, String> {
    if edge == 0 || edge > MAX_EDGE {
        return Err("Kích thước xem trước không hợp lệ".into());
    }
    uuid::Uuid::parse_str(thread).map_err(|_| "Sai phiên")?;
    let path = crate::data::Rollout::source_path(thread).ok_or("Không tìm thấy phiên")?;
    let mut input = crate::transport::media_host::reader(&path, offset)?;
    let mut spans = crate::transport::media_host::Spans::default();
    let mut line = Vec::new();
    let (_, complete) =
        crate::transport::media_host::record(&mut input, &mut line, Some(&mut spans))
            .map_err(|error| error.to_string())?;
    if !complete {
        return Err("Tin gốc chưa hoàn tất".into());
    }
    let record: Value = serde_json::from_slice(&line).map_err(|_| "Không đọc được tin gốc")?;
    let record = crate::data::claude::native(record);
    let url = crate::transport::media_host::pictures(&record)
        .ok_or("Tin không có ảnh")?
        .iter()
        .filter_map(crate::transport::media_host::inline_url)
        .nth(index)
        .ok_or("Không tìm thấy ảnh trong tin này")?;
    let (prefix, encoded) = url.split_once(',').ok_or("Ảnh không hợp lệ")?;
    let file = crate::transport::media_host::kept(url).transpose()?;
    let encoded = file.as_deref().unwrap_or(encoded);
    let format = match prefix {
        "data:image/png;base64" => ImageFormat::Png,
        "data:image/jpeg;base64" => ImageFormat::Jpeg,
        "data:image/gif;base64" => ImageFormat::Gif,
        "data:image/webp;base64" => ImageFormat::WebP,
        _ => return Err("Chưa hỗ trợ định dạng ảnh".into()),
    };
    let stored;
    let encoded = if let Some((start, length)) = spans.range(url) {
        if length > MAX_ENCODED {
            return Err("Ảnh vượt giới hạn xem trước".into());
        }
        let absolute = offset.checked_add(start).ok_or("Vị trí ảnh không hợp lệ")?;
        input
            .seek(SeekFrom::Start(absolute))
            .map_err(|_| "Tin đã thay đổi")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| "Không đủ bộ nhớ xem trước ảnh")?;
        bytes.resize(length, 0);
        input
            .read_exact(&mut bytes)
            .map_err(|_| "Tin đã thay đổi")?;
        stored = bytes;
        stored.as_slice()
    } else {
        encoded.as_bytes()
    };
    if encoded.is_empty() || encoded.len() > MAX_ENCODED {
        return Err("Ảnh vượt giới hạn xem trước".into());
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "Dữ liệu ảnh không hợp lệ")?;
    if image::guess_format(&bytes).ok() != Some(format) {
        return Err("Nội dung không khớp định dạng ảnh".into());
    }
    // A bad codec input must not unwind through the background UI loader.
    std::panic::catch_unwind(|| thumbnail(&bytes, format, edge, tile))
        .map_err(|_| "Không giải mã được ảnh")?
}

/// Draft images come from a local user selection, not a path in a received message.
pub fn draft(path: &std::path::Path, edge: u32) -> Result<RgbaImage, String> {
    let input = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    input
        .take((MAX_ENCODED + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_ENCODED {
        return Err("Ảnh vượt giới hạn xem trước".into());
    }
    let format = image::guess_format(&bytes).map_err(|e| e.to_string())?;
    thumbnail(&bytes, format, edge, true)
}

fn thumbnail(
    bytes: &[u8],
    format: ImageFormat,
    edge: u32,
    tile: bool,
) -> Result<RgbaImage, String> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || decoder.total_bytes() > MAX_DECODED
    {
        return Err("Kích thước ảnh vượt giới hạn xem trước".into());
    }
    let orientation = decoder.orientation().map_err(|error| error.to_string())?;
    let mut image =
        image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    if tile {
        return Ok(crate::desktop_video::tiles::square(
            &image.into_rgba8(),
            edge,
        ));
    }
    if image.width() > edge || image.height() > edge {
        image = image.thumbnail(edge, edge);
    }
    Ok(image.into_rgba8())
}

/// Decode only bytes from the history-authorized local file reader. The same
/// dimensions/allocation/orientation bounds apply to desktop and paired phone.
pub(crate) fn linked_bytes(bytes: &[u8], edge: u32, tile: bool) -> Result<RgbaImage, String> {
    if edge == 0 || edge > MAX_EDGE || bytes.is_empty() || bytes.len() > 32 * 1024 * 1024 {
        return Err("Ảnh vượt giới hạn xem trước".into());
    }
    let format = image::guess_format(bytes).map_err(|_| "Tệp không phải ảnh hợp lệ")?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return Err("Chưa hỗ trợ định dạng ảnh".into());
    }
    std::panic::catch_unwind(|| thumbnail(bytes, format, edge, tile))
        .map_err(|_| "Không giải mã được ảnh")?
}

#[cfg(test)]
mod linked_image_tests {
    use super::*;

    #[test]
    fn linked_image_decoder_shares_thumbnail_viewer_bounds_and_checks_content() {
        let source = image::RgbaImage::from_pixel(120, 60, image::Rgba([30, 90, 180, 255]));
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(source)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        assert_eq!(linked_bytes(&png, 48, true).unwrap().dimensions(), (48, 48));
        assert_eq!(
            linked_bytes(&png, 48, false).unwrap().dimensions(),
            (48, 24)
        );
        assert!(linked_bytes(b"not a PNG", 48, false).is_err());
        assert!(linked_bytes(&png, 0, false).is_err());
        assert!(linked_bytes(&png, MAX_EDGE + 1, false).is_err());
    }
}
