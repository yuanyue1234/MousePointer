use crate::cursor_codec::{
    CursorFormatError, is_ani_data, is_cur_data, parse_ani, parse_cur_entries,
};
use image::{Delay, Frame, ImageFormat, ImageReader, Limits, RgbaImage};
use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
};

const MAX_CURSOR_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DECODED_BYTES: u64 = 64 * 1024 * 1024;

pub fn load_preview(path: &Path) -> io::Result<Vec<Frame>> {
    decode_preview(&read_cursor(path)?)
}

/// Thumbnail grids only need the first displayed frame, including ANI sequence remapping.
pub fn load_thumbnail(path: &Path) -> io::Result<RgbaImage> {
    decode_icon(first_frame(&read_cursor(path)?)?)
}

fn first_frame(bytes: &[u8]) -> io::Result<&[u8]> {
    if !is_ani_data(bytes) {
        return Ok(bytes);
    }
    let metadata = parse_ani(&bytes).map_err(invalid_cursor)?;
    let step = metadata
        .playback_steps()
        .into_iter()
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "动画中没有可播放的帧"))?;
    Ok(metadata.frames[step.frame_index])
}

/// Match the displayed ANI step and the largest CUR entry used by decode_icon.
pub fn hotspot_preview(path: &Path) -> io::Result<(RgbaImage, Option<(f64, f64)>)> {
    let bytes = read_cursor(path)?;
    let frame = first_frame(&bytes)?;
    let ratio = if is_cur_data(frame) {
        Some(largest_entry(frame)?.hotspot_ratio())
    } else {
        None
    };
    Ok((decode_icon(frame)?, ratio))
}
pub fn validate_cursor_file(path: &Path) -> io::Result<()> {
    let bytes = read_cursor(path)?;
    if is_ani_data(&bytes) {
        parse_ani(&bytes).map(drop).map_err(invalid_cursor)
    } else {
        parse_cur_entries(&bytes).map(drop).map_err(invalid_cursor)
    }
}

fn read_cursor(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_CURSOR_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CURSOR_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "指针预览文件过大",
        ));
    }
    Ok(bytes)
}

pub fn decode_preview(bytes: &[u8]) -> io::Result<Vec<Frame>> {
    if !is_ani_data(bytes) {
        return Ok(vec![Frame::new(decode_icon(bytes)?)]);
    }
    let metadata = parse_ani(bytes).map_err(invalid_cursor)?;
    let mut cached = vec![None; metadata.frames.len()];
    let mut memory = 0;
    metadata
        .playback_steps()
        .into_iter()
        .map(|step| {
            let cached_frame = &mut cached[step.frame_index];
            if cached_frame.is_none() {
                let image = decode_icon(metadata.frames[step.frame_index])?;
                reserve_decoded(&mut memory, &image)?;
                *cached_frame = Some(image);
            }
            let image = cached_frame.as_ref().expect("decoded above");
            reserve_decoded(&mut memory, image)?;
            Ok(Frame::from_parts(
                image.clone(),
                0,
                0,
                Delay::from_numer_denom_ms(step.duration_ms, 1),
            ))
        })
        .collect()
}

fn reserve_decoded(total: &mut u64, image: &RgbaImage) -> io::Result<()> {
    *total += image.as_raw().len() as u64;
    if *total > MAX_DECODED_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "指针预览帧数据过大",
        ));
    }
    Ok(())
}

fn largest_entry(bytes: &[u8]) -> io::Result<crate::cursor_codec::CursorEntry> {
    parse_cur_entries(bytes).map_err(invalid_cursor)?
        .into_iter()
        .max_by_key(|entry| u32::from(entry.width) * u32::from(entry.height))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "CUR 未包含图像"))
}

fn decode_icon(bytes: &[u8]) -> io::Result<RgbaImage> {
    if !is_cur_data(bytes) {
        return read_icon(bytes);
    }
    let entry = largest_entry(bytes)?;
    let payload = entry
        .payload(bytes)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "CUR 图像数据不完整"))?;
    let mut icon = Vec::with_capacity(22 + payload.len());
    icon.extend_from_slice(&[
        0,
        0,
        1,
        0,
        1,
        0,
        entry.width as u8,
        entry.height as u8,
        0,
        0,
    ]);
    icon.extend_from_slice(&1u16.to_le_bytes());
    icon.extend_from_slice(&32u16.to_le_bytes());
    icon.extend_from_slice(&entry.image_size.to_le_bytes());
    icon.extend_from_slice(&22u32.to_le_bytes());
    icon.extend_from_slice(payload);
    read_icon(&icon)
}

fn read_icon(bytes: &[u8]) -> io::Result<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Ico);
    let mut limits = Limits::default();
    limits.max_image_width = Some(256);
    limits.max_image_height = Some(256);
    limits.max_alloc = Some(2 * 1024 * 1024);
    reader.limits(limits);
    reader
        .decode()
        .map(|image| image.into_rgba8())
        .map_err(io::Error::other)
}

fn invalid_cursor(error: CursorFormatError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, codecs::ico::IcoEncoder};

    #[test]
    fn cursor_with_png_payload_preserves_rgba_pixels() {
        let pixels = [255, 30, 20, 127, 0, 128, 255, 255];
        let mut cursor = Vec::new();
        IcoEncoder::new(&mut cursor)
            .write_image(&pixels, 2, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        cursor[2] = 2;
        cursor[10..14].fill(0);
        let frames = decode_preview(&cursor).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].buffer().as_raw(), &pixels);
    }

    #[test]
    #[cfg(windows)]
    fn windows_inbox_cursor_and_animation_decode() {
        let Some(system_root) = std::env::var_os("SystemRoot") else {
            return;
        };
        let cursors = Path::new(&system_root).join("Cursors");
        for (name, animated) in [("aero_arrow.cur", false), ("aero_busy.ani", true)] {
            let path = cursors.join(name);
            if path.exists() {
                let frames = load_preview(&path).unwrap();
                assert!(!frames.is_empty());
                assert_eq!(frames.len() > 1, animated);
            }
        }
    }
}
