//! Pure Rust CUR and ANI container validation, metadata parsing, hotspot handling,
//! and animation sequence/timing helpers matching `cursor_core/cursor_codec.py`.

use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

const HEADER_SIZE: usize = 6;
const DIR_ENTRY_SIZE: usize = 16;
const MAX_DIR_ENTRIES: usize = 256;
const RIFF_HEADER_SIZE: usize = 12;
const CHUNK_HEADER_SIZE: usize = 8;
const ANIH_SIZE: usize = 36;
const DEFAULT_ANI_RATE_JIFFIES: u32 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorFormatError {
    pub message: String,
}

impl CursorFormatError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for CursorFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for CursorFormatError {}

impl From<io::Error> for CursorFormatError {
    fn from(err: io::Error) -> Self {
        Self::new(err.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorEntry {
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub image_size: u32,
    pub image_offset: u32,
}

impl CursorEntry {
    pub fn hotspot_ratio(&self) -> (f64, f64) {
        let x = if self.width <= 1 {
            0.0
        } else {
            f64::from(self.hotspot_x) / f64::from(self.width - 1)
        };
        let y = if self.height <= 1 {
            0.0
        } else {
            f64::from(self.hotspot_y) / f64::from(self.height - 1)
        };
        (x, y)
    }

    pub fn payload<'a>(&self, data: &'a [u8]) -> Option<&'a [u8]> {
        let start = usize::try_from(self.image_offset).ok()?;
        let size = usize::try_from(self.image_size).ok()?;
        let end = start.checked_add(size)?;
        data.get(start..end)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AniStep {
    pub frame_index: usize,
    pub rate_jiffies: u32,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AniMetadata<'a> {
    pub frames: Vec<&'a [u8]>,
    pub sequence: Vec<u32>,
    pub rates: Vec<u32>,
    pub default_rate: u32,
    pub declared_frames: u32,
    pub declared_steps: u32,
}

impl AniMetadata<'_> {
    pub fn effective_sequence(&self) -> Vec<usize> {
        if self.sequence.is_empty() {
            (0..self.frames.len()).collect()
        } else {
            self.sequence.iter().map(|&idx| idx as usize).collect()
        }
    }

    pub fn effective_rates(&self) -> Vec<u32> {
        let step_count = if !self.sequence.is_empty() {
            self.sequence.len()
        } else {
            self.frames.len()
        };
        (0..step_count)
            .map(|index| self.rates.get(index).copied().unwrap_or(self.default_rate))
            .collect()
    }

    pub fn playback_steps(&self) -> Vec<AniStep> {
        let sequence = self.effective_sequence();
        sequence
            .into_iter()
            .enumerate()
            .filter(|&(_, frame_index)| frame_index < self.frames.len())
            .map(|(step_index, frame_index)| {
                let rate_jiffies = self
                    .rates
                    .get(step_index)
                    .copied()
                    .unwrap_or(self.default_rate);
                AniStep {
                    frame_index,
                    rate_jiffies,
                    duration_ms: jiffies_to_ms(rate_jiffies),
                }
            })
            .collect()
    }

    pub fn first_cur_hotspot_ratio(&self) -> Result<Option<(f64, f64)>, CursorFormatError> {
        let Some(first_frame) = self.frames.first() else {
            return Ok(None);
        };
        if !is_cur_data(first_frame) {
            return Ok(None);
        }
        let entries = parse_cur_entries(first_frame)?;
        Ok(entries.first().map(CursorEntry::hotspot_ratio))
    }
}

pub fn is_ani_data(data: &[u8]) -> bool {
    data.len() >= RIFF_HEADER_SIZE && &data[0..4] == b"RIFF" && &data[8..12] == b"ACON"
}

pub fn is_cur_data(data: &[u8]) -> bool {
    data.len() >= HEADER_SIZE && &data[0..4] == b"\x00\x00\x02\x00"
}

pub fn is_ico_data(data: &[u8]) -> bool {
    data.len() >= HEADER_SIZE && &data[0..4] == b"\x00\x00\x01\x00"
}

pub fn jiffies_to_ms(jiffies: u32) -> u32 {
    let effective = f64::from(jiffies.max(1));
    let ms = (effective * 1000.0 / 60.0).round_ties_even();
    if ms <= 1.0 {
        1
    } else if ms >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        ms as u32
    }
}

fn read_u16_le(data: &[u8], offset: usize) -> Result<u16, CursorFormatError> {
    let slice = data
        .get(offset..offset + 2)
        .ok_or_else(|| CursorFormatError::new("数据读取越界"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(data: &[u8], offset: usize) -> Result<u32, CursorFormatError> {
    let slice = data
        .get(offset..offset + 4)
        .ok_or_else(|| CursorFormatError::new("数据读取越界"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub fn validate_icon_directory(
    data: &[u8],
    expected_type: u16,
) -> Result<usize, CursorFormatError> {
    if data.len() < HEADER_SIZE {
        return Err(CursorFormatError::new("图标文件头不完整"));
    }
    let reserved = read_u16_le(data, 0)?;
    let image_type = read_u16_le(data, 2)?;
    let count = usize::from(read_u16_le(data, 4)?);
    if reserved != 0 || image_type != expected_type || count == 0 || count > MAX_DIR_ENTRIES {
        return Err(CursorFormatError::new("图标文件头无效"));
    }
    let table_end = HEADER_SIZE + count * DIR_ENTRY_SIZE;
    if table_end > data.len() {
        return Err(CursorFormatError::new("图标目录不完整"));
    }
    for index in 0..count {
        let offset = HEADER_SIZE + index * DIR_ENTRY_SIZE;
        let image_size = read_u32_le(data, offset + 8)?;
        let image_offset = read_u32_le(data, offset + 12)?;
        let image_offset_usize = usize::try_from(image_offset)
            .map_err(|_| CursorFormatError::new("图标图像数据不完整"))?;
        let image_size_usize = usize::try_from(image_size)
            .map_err(|_| CursorFormatError::new("图标图像数据不完整"))?;
        let image_end = image_offset_usize
            .checked_add(image_size_usize)
            .ok_or_else(|| CursorFormatError::new("图标图像数据不完整"))?;
        if image_size == 0 || image_offset_usize < table_end || image_end > data.len() {
            return Err(CursorFormatError::new("图标图像数据不完整"));
        }
        if expected_type == 2 {
            let (width, height) = cursor_dimensions(data, offset);
            if read_u16_le(data, offset + 4)? >= width || read_u16_le(data, offset + 6)? >= height {
                return Err(CursorFormatError::new("CUR 热点坐标越界"));
            }
        }
    }
    Ok(count)
}

pub fn parse_cur_entries(data: &[u8]) -> Result<Vec<CursorEntry>, CursorFormatError> {
    let count = validate_icon_directory(data, 2)?;
    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let offset = HEADER_SIZE + index * DIR_ENTRY_SIZE;
        let (width, height) = cursor_dimensions(data, offset);
        let hotspot_x = read_u16_le(data, offset + 4)?;
        let hotspot_y = read_u16_le(data, offset + 6)?;
        let image_size = read_u32_le(data, offset + 8)?;
        let image_offset = read_u32_le(data, offset + 12)?;
        entries.push(CursorEntry {
            width,
            height,
            hotspot_x,
            hotspot_y,
            image_size,
            image_offset,
        });
    }
    Ok(entries)
}

fn cursor_dimensions(data: &[u8], offset: usize) -> (u16, u16) {
    let dimension = |byte| if byte == 0 { 256 } else { u16::from(byte) };
    (dimension(data[offset]), dimension(data[offset + 1]))
}

fn clamp_ratio(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

fn compute_hotspot_coord(ratio: f64, extent: u16) -> u16 {
    if extent <= 1 {
        return 0;
    }
    let max_coord = extent - 1;
    let scaled = (ratio * f64::from(max_coord)).round_ties_even();
    if scaled <= 0.0 {
        0
    } else if scaled >= f64::from(max_coord) {
        max_coord
    } else {
        scaled as u16
    }
}

pub fn rewrite_cur_hotspot_bytes(
    data: &[u8],
    hotspot_ratio: (f64, f64),
) -> Result<Vec<u8>, CursorFormatError> {
    let entries = parse_cur_entries(data)?;
    let ratio_x = clamp_ratio(hotspot_ratio.0);
    let ratio_y = clamp_ratio(hotspot_ratio.1);
    let mut rewritten = data.to_vec();
    for (index, entry) in entries.iter().enumerate() {
        let hot_x = compute_hotspot_coord(ratio_x, entry.width);
        let hot_y = compute_hotspot_coord(ratio_y, entry.height);
        let offset = HEADER_SIZE + index * DIR_ENTRY_SIZE + 4;
        rewritten[offset..offset + 2].copy_from_slice(&hot_x.to_le_bytes());
        rewritten[offset + 2..offset + 4].copy_from_slice(&hot_y.to_le_bytes());
    }
    Ok(rewritten)
}

fn riff_end(data: &[u8]) -> Result<usize, CursorFormatError> {
    if !is_ani_data(data) {
        return Err(CursorFormatError::new("ANI 文件头无效"));
    }
    let size = read_u32_le(data, 4)?;
    let size_usize = usize::try_from(size).map_err(|_| CursorFormatError::new("ANI 数据不完整"))?;
    let end = if size_usize == data.len() {
        data.len()
    } else {
        CHUNK_HEADER_SIZE
            .checked_add(size_usize)
            .ok_or_else(|| CursorFormatError::new("ANI 数据不完整"))?
    };
    if size < 4 || end > data.len() {
        return Err(CursorFormatError::new("ANI 数据不完整"));
    }
    Ok(end)
}

struct ChunkSpan<'a> {
    id: &'a [u8; 4],
    payload_start: usize,
    payload_end: usize,
}

fn next_chunk<'a>(
    data: &'a [u8],
    position: &mut usize,
    end: usize,
) -> Result<Option<ChunkSpan<'a>>, CursorFormatError> {
    let offset = *position;
    if offset == end {
        return Ok(None);
    }
    if end - offset < CHUNK_HEADER_SIZE {
        return Err(CursorFormatError::new("ANI 块目录不完整"));
    }
    let id: &'a [u8; 4] = data[offset..offset + 4]
        .try_into()
        .map_err(|_| CursorFormatError::new("ANI 块目录不完整"))?;
    let size = read_u32_le(data, offset + 4)?;
    let size_usize = usize::try_from(size).map_err(|_| CursorFormatError::new("ANI 块数据越界"))?;
    let payload_start = offset + CHUNK_HEADER_SIZE;
    let payload_end = payload_start
        .checked_add(size_usize)
        .ok_or_else(|| CursorFormatError::new("ANI 块数据越界"))?;
    let padded_end = payload_end
        .checked_add(size_usize & 1)
        .ok_or_else(|| CursorFormatError::new("ANI 块数据越界"))?;
    if payload_end > end || padded_end > end {
        return Err(CursorFormatError::new("ANI 块数据越界"));
    }
    *position = padded_end;
    Ok(Some(ChunkSpan {
        id,
        payload_start,
        payload_end,
    }))
}

fn unpack_u32_array(payload: &[u8], error_message: &str) -> Result<Vec<u32>, CursorFormatError> {
    if payload.len() % 4 != 0 {
        return Err(CursorFormatError::new(error_message));
    }
    Ok(payload
        .chunks_exact(4)
        .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .collect())
}

pub fn parse_ani(data: &[u8]) -> Result<AniMetadata<'_>, CursorFormatError> {
    let end = riff_end(data)?;
    let mut frames = Vec::new();
    let mut sequence: Vec<u32> = Vec::new();
    let mut rates: Vec<u32> = Vec::new();
    let mut default_rate = DEFAULT_ANI_RATE_JIFFIES;
    let mut declared_frames = 0u32;
    let mut declared_steps = 0u32;
    let mut header_seen = false;

    let mut position = RIFF_HEADER_SIZE;
    while let Some(chunk) = next_chunk(data, &mut position, end)? {
        let payload = &data[chunk.payload_start..chunk.payload_end];
        match chunk.id {
            b"anih" => {
                if payload.len() < ANIH_SIZE {
                    return Err(CursorFormatError::new("ANI 动画头不完整"));
                }
                let cb_size = read_u32_le(payload, 0)?;
                if cb_size < ANIH_SIZE as u32 {
                    return Err(CursorFormatError::new("ANI 动画头无效"));
                }
                declared_frames = read_u32_le(payload, 4)?;
                declared_steps = read_u32_le(payload, 8)?;
                default_rate = read_u32_le(payload, 28)?.max(1);
                let flags = read_u32_le(payload, 32)?;
                if (flags & 0x1) == 0 {
                    return Err(CursorFormatError::new("ANI 非图标帧暂不支持"));
                }
                header_seen = true;
            }
            b"seq " => {
                sequence = unpack_u32_array(payload, "ANI seq 块长度无效")?;
            }
            b"rate" => {
                rates = unpack_u32_array(payload, "ANI rate 块长度无效")?;
            }
            b"LIST" if payload.len() >= 4 && &payload[0..4] == b"fram" => {
                let mut position = chunk.payload_start + 4;
                while let Some(child) = next_chunk(data, &mut position, chunk.payload_end)? {
                    if child.id == b"icon" {
                        let frame = &data[child.payload_start..child.payload_end];
                        if is_cur_data(frame) {
                            validate_icon_directory(frame, 2)?;
                        } else if is_ico_data(frame) {
                            validate_icon_directory(frame, 1)?;
                        } else {
                            return Err(CursorFormatError::new("ANI 内含无效图标帧"));
                        }
                        frames.push(frame);
                    }
                }
            }
            _ => {}
        }
    }

    if !header_seen {
        return Err(CursorFormatError::new("ANI 缺少有效动画信息"));
    }
    if frames.is_empty() {
        return Err(CursorFormatError::new("ANI 不含有效 CUR 帧"));
    }
    if declared_frames as usize != frames.len() {
        return Err(CursorFormatError::new(format!(
            "ANI 声明 {declared_frames} 帧，实际包含 {} 帧",
            frames.len()
        )));
    }
    if declared_steps == 0 {
        return Err(CursorFormatError::new("ANI 播放步数无效"));
    }
    if !sequence.is_empty() && sequence.len() != declared_steps as usize {
        return Err(CursorFormatError::new("ANI seq 数量与播放步数不一致"));
    }
    if sequence.is_empty() && declared_steps as usize != frames.len() {
        return Err(CursorFormatError::new(
            "ANI 未提供 seq，播放步数必须等于帧数",
        ));
    }
    if !rates.is_empty() && rates.len() != declared_steps as usize {
        return Err(CursorFormatError::new("ANI rate 数量与播放步数不一致"));
    }
    if !sequence.is_empty()
        && sequence
            .iter()
            .any(|&index| (index as usize) >= frames.len())
    {
        return Err(CursorFormatError::new("ANI seq 引用了不存在的帧"));
    }

    Ok(AniMetadata {
        frames,
        sequence,
        rates,
        default_rate,
        declared_frames,
        declared_steps,
    })
}

pub fn rewrite_ani_hotspot_bytes(
    data: &[u8],
    hotspot_ratio: (f64, f64),
) -> Result<Vec<u8>, CursorFormatError> {
    parse_ani(data)?;
    let mut rewritten = data.to_vec();
    let end = riff_end(data)?;
    let mut position = RIFF_HEADER_SIZE;
    while let Some(chunk) = next_chunk(data, &mut position, end)? {
        if chunk.id != b"LIST"
            || chunk.payload_end - chunk.payload_start < 4
            || &data[chunk.payload_start..chunk.payload_start + 4] != b"fram"
        {
            continue;
        }
        let mut position = chunk.payload_start + 4;
        while let Some(child) = next_chunk(data, &mut position, chunk.payload_end)? {
            if child.id != b"icon" {
                continue;
            }
            let frame_slice = &data[child.payload_start..child.payload_end];
            if !is_cur_data(frame_slice) {
                return Err(CursorFormatError::new(
                    "此 ANI 使用 ICO 帧，可以导入和应用，但暂不支持修改热点",
                ));
            }
            let updated_frame = rewrite_cur_hotspot_bytes(frame_slice, hotspot_ratio)?;
            rewritten[child.payload_start..child.payload_end].copy_from_slice(&updated_frame);
        }
    }
    Ok(rewritten)
}

pub fn native_hotspot_ratio(data: &[u8]) -> Result<Option<(f64, f64)>, CursorFormatError> {
    if is_ani_data(data) {
        let metadata = parse_ani(data)?;
        return metadata.first_cur_hotspot_ratio();
    }
    if is_cur_data(data) {
        let entries = parse_cur_entries(data)?;
        return Ok(entries.first().map(CursorEntry::hotspot_ratio));
    }
    Ok(None)
}

pub fn path_hotspot_ratio(path: &Path) -> Result<Option<(f64, f64)>, CursorFormatError> {
    let data = fs::read(path)?;
    native_hotspot_ratio(&data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn build_cur(entries: &[(u16, u16, u16, u16)]) -> Vec<u8> {
        let mut table = Vec::new();
        table.extend_from_slice(&0u16.to_le_bytes());
        table.extend_from_slice(&2u16.to_le_bytes());
        table.extend_from_slice(&(entries.len() as u16).to_le_bytes());

        let mut payload = Vec::new();
        let mut offset = HEADER_SIZE + DIR_ENTRY_SIZE * entries.len();
        for &(width, height, hot_x, hot_y) in entries {
            let image = vec![
                b'P',
                b'N',
                b'G',
                (width & 0xff) as u8,
                (height & 0xff) as u8,
            ];
            table.push(if width < 256 { width as u8 } else { 0 });
            table.push(if height < 256 { height as u8 } else { 0 });
            table.push(0);
            table.push(0);
            table.extend_from_slice(&hot_x.to_le_bytes());
            table.extend_from_slice(&hot_y.to_le_bytes());
            table.extend_from_slice(&(image.len() as u32).to_le_bytes());
            table.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += image.len();
            payload.extend_from_slice(&image);
        }
        table.extend_from_slice(&payload);
        table
    }

    fn build_chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len() + (payload.len() & 1));
        out.extend_from_slice(kind);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() & 1 == 1 {
            out.push(0);
        }
        out
    }

    fn build_anih(frames: u32, steps: u32, default_rate: u32, flags: u32) -> Vec<u8> {
        let values = [36u32, frames, steps, 0, 0, 0, 0, default_rate, flags];
        let mut out = Vec::with_capacity(36);
        for value in values {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    fn pack_u32s(values: &[u32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(values.len() * 4);
        for value in values {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }

    fn build_ani(frames: &[Vec<u8>]) -> Vec<u8> {
        let header = build_anih(frames.len() as u32, 3, 7, 1);
        let second = (frames.len() - 1).min(1) as u32;
        let sequence = [second, 0, second];

        let mut fram = Vec::from(*b"fram");
        for frame in frames {
            fram.extend_from_slice(&build_chunk(b"icon", frame));
        }
        fram.extend_from_slice(&build_chunk(b"JUNK", b"keep-me"));

        let mut payload = Vec::from(*b"ACON");
        payload.extend_from_slice(&build_chunk(b"anih", &header));
        payload.extend_from_slice(&build_chunk(b"LIST", &fram));
        payload.extend_from_slice(&build_chunk(b"seq ", &pack_u32s(&sequence)));
        payload.extend_from_slice(&build_chunk(b"rate", &pack_u32s(&[4, 5, 6])));
        payload.extend_from_slice(&build_chunk(b"AUTH", b"author"));

        let mut riff = Vec::from(*b"RIFF");
        riff.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        riff.extend_from_slice(&payload);
        riff
    }

    #[test]
    fn cur_parse_and_rewrite_updates_every_resolution_with_normalized_ratio() {
        let source = build_cur(&[(32, 32, 0, 0), (64, 48, 3, 4)]);
        let rewritten = rewrite_cur_hotspot_bytes(&source, (0.5, 1.0)).unwrap();
        let entries = parse_cur_entries(&rewritten).unwrap();

        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.hotspot_x, entry.hotspot_y))
                .collect::<Vec<_>>(),
            vec![(16, 31), (32, 47)]
        );
        assert_eq!(&source[38..], &rewritten[38..]);
        assert_eq!(entries[0].payload(&rewritten), Some(&b"PNG\x20\x20"[..]));
    }

    #[test]
    fn cur_supports_256_dimension_and_ties_to_even_and_1x1_hotspot() {
        let source_256 = build_cur(&[(256, 256, 255, 128), (1, 1, 0, 0), (30, 30, 0, 0)]);
        let entries = parse_cur_entries(&source_256).unwrap();
        assert_eq!(entries[0].width, 256);
        assert_eq!(entries[0].height, 256);
        assert_eq!(entries[1].hotspot_ratio(), (0.0, 0.0));

        // 0.5 * 29 = 14.5 -> Python round(14.5) == 14 (round half to even)
        let rewritten = rewrite_cur_hotspot_bytes(&source_256, (0.5, -0.5)).unwrap();
        let updated = parse_cur_entries(&rewritten).unwrap();
        assert_eq!((updated[0].hotspot_x, updated[0].hotspot_y), (128, 0));
        assert_eq!((updated[1].hotspot_x, updated[1].hotspot_y), (0, 0));
        assert_eq!((updated[2].hotspot_x, updated[2].hotspot_y), (14, 0));

        let nan_rewritten = rewrite_cur_hotspot_bytes(&source_256, (f64::NAN, 2.5)).unwrap();
        let nan_entries = parse_cur_entries(&nan_rewritten).unwrap();
        assert_eq!(
            (nan_entries[2].hotspot_x, nan_entries[2].hotspot_y),
            (0, 29)
        );
    }

    #[test]
    fn cur_boundary_and_header_validations() {
        assert!(parse_cur_entries(&[0, 0, 2]).is_err());

        let mut bad_type = build_cur(&[(32, 32, 0, 0)]);
        bad_type[2] = 1;
        assert!(is_ico_data(&bad_type));
        assert!(!is_cur_data(&bad_type));
        assert!(parse_cur_entries(&bad_type).is_err());
        assert_eq!(validate_icon_directory(&bad_type, 1).unwrap(), 1);

        let mut bad_reserved = build_cur(&[(32, 32, 0, 0)]);
        bad_reserved[0] = 1;
        assert!(parse_cur_entries(&bad_reserved).is_err());

        let zero_count = [0, 0, 2, 0, 0, 0];
        assert!(parse_cur_entries(&zero_count).is_err());

        let too_many = [0, 0, 2, 0, 1, 1]; // count = 257
        assert!(parse_cur_entries(&too_many).is_err());

        let short_table = [0, 0, 2, 0, 1, 0, 32, 32];
        assert!(parse_cur_entries(&short_table).is_err());

        let mut zero_size = build_cur(&[(32, 32, 0, 0)]);
        zero_size[14..18].copy_from_slice(&0u32.to_le_bytes());
        assert!(parse_cur_entries(&zero_size).is_err());

        let mut offset_inside_table = build_cur(&[(32, 32, 0, 0)]);
        offset_inside_table[18..22].copy_from_slice(&10u32.to_le_bytes());
        assert!(parse_cur_entries(&offset_inside_table).is_err());

        let mut overflow_offset = build_cur(&[(32, 32, 0, 0)]);
        overflow_offset[14..18].copy_from_slice(&100u32.to_le_bytes());
        overflow_offset[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_cur_entries(&overflow_offset).is_err());

        let hotspot_oob = build_cur(&[(32, 32, 32, 0)]);
        assert!(parse_cur_entries(&hotspot_oob).is_err());
        let hotspot_oob_y = build_cur(&[(32, 32, 0, 32)]);
        assert!(parse_cur_entries(&hotspot_oob_y).is_err());
        let hotspot_oob_256 = build_cur(&[(256, 256, 256, 0)]);
        assert!(parse_cur_entries(&hotspot_oob_256).is_err());
    }

    #[test]
    fn ani_rewrite_preserves_structure_sequence_rates_and_unknown_chunks() {
        let source = build_ani(&[build_cur(&[(32, 32, 1, 2)]), build_cur(&[(64, 64, 3, 4)])]);
        let rewritten = rewrite_ani_hotspot_bytes(&source, (1.0, 0.5)).unwrap();
        let metadata = parse_ani(&rewritten).unwrap();

        assert_eq!(metadata.sequence, vec![1, 0, 1]);
        assert_eq!(metadata.rates, vec![4, 5, 6]);
        assert_eq!(metadata.default_rate, 7);
        assert_eq!(metadata.declared_frames, 2);
        assert_eq!(metadata.declared_steps, 3);
        assert_eq!(metadata.effective_sequence(), vec![1, 0, 1]);
        assert_eq!(metadata.effective_rates(), vec![4, 5, 6]);
        assert_eq!(
            metadata.playback_steps(),
            vec![
                AniStep {
                    frame_index: 1,
                    rate_jiffies: 4,
                    duration_ms: 67,
                },
                AniStep {
                    frame_index: 0,
                    rate_jiffies: 5,
                    duration_ms: 83,
                },
                AniStep {
                    frame_index: 1,
                    rate_jiffies: 6,
                    duration_ms: 100,
                },
            ]
        );

        let hotspots: Vec<(u16, u16)> = metadata
            .frames
            .iter()
            .map(|frame| {
                let entry = parse_cur_entries(frame).unwrap()[0];
                (entry.hotspot_x, entry.hotspot_y)
            })
            .collect();
        assert_eq!(hotspots, vec![(31, 16), (63, 32)]);
        assert!(rewritten.windows(7).any(|w| w == b"keep-me"));
        assert!(rewritten.windows(6).any(|w| w == b"author"));
        assert_eq!(source.len(), rewritten.len());
    }

    #[test]
    fn ani_default_sequence_and_timing_when_seq_and_rate_omitted() {
        let frame0 = build_cur(&[(32, 32, 0, 0)]);
        let frame1 = build_cur(&[(32, 32, 4, 4)]);
        let header = build_anih(2, 2, 0, 1); // default_rate 0 clamps to 1
        let mut fram = Vec::from(*b"fram");
        fram.extend_from_slice(&build_chunk(b"icon", &frame0));
        fram.extend_from_slice(&build_chunk(b"icon", &frame1));
        let mut payload = Vec::from(*b"ACON");
        payload.extend_from_slice(&build_chunk(b"anih", &header));
        payload.extend_from_slice(&build_chunk(b"LIST", &fram));
        let mut ani = Vec::from(*b"RIFF");
        // Use total-length quirk (`size == total_len`) to verify `_riff_end` parity.
        let total_len = (8 + payload.len()) as u32;
        ani.extend_from_slice(&total_len.to_le_bytes());
        ani.extend_from_slice(&payload);

        let metadata = parse_ani(&ani).unwrap();
        assert_eq!(metadata.default_rate, 1);
        assert!(metadata.sequence.is_empty());
        assert!(metadata.rates.is_empty());
        assert_eq!(metadata.effective_sequence(), vec![0, 1]);
        assert_eq!(metadata.effective_rates(), vec![1, 1]);
        assert_eq!(
            metadata.playback_steps(),
            vec![
                AniStep {
                    frame_index: 0,
                    rate_jiffies: 1,
                    duration_ms: 17,
                },
                AniStep {
                    frame_index: 1,
                    rate_jiffies: 1,
                    duration_ms: 17,
                },
            ]
        );
        assert_eq!(jiffies_to_ms(0), 17);
        assert_eq!(jiffies_to_ms(6), 100);
    }

    #[test]
    fn native_and_path_hotspot_reading_and_ico_frame_handling() {
        let cur_source = build_cur(&[(32, 16, 7, 5)]);
        let ani_source = build_ani(&[cur_source.clone()]);
        let (x, y) = native_hotspot_ratio(&ani_source).unwrap().unwrap();
        assert!((x - 7.0 / 31.0).abs() < 1e-12);
        assert!((y - 5.0 / 15.0).abs() < 1e-12);

        let (cx, cy) = native_hotspot_ratio(&cur_source).unwrap().unwrap();
        assert!((cx - 7.0 / 31.0).abs() < 1e-12);
        assert!((cy - 5.0 / 15.0).abs() < 1e-12);

        assert_eq!(native_hotspot_ratio(b"not-a-cursor").unwrap(), None);

        let mut ico = build_cur(&[(32, 32, 0, 0)]);
        ico[2..4].copy_from_slice(&1u16.to_le_bytes());
        let ico_ani = build_ani(&[ico]);
        assert_eq!(parse_ani(&ico_ani).unwrap().frames.len(), 1);
        assert_eq!(native_hotspot_ratio(&ico_ani).unwrap(), None);
        assert!(rewrite_ani_hotspot_bytes(&ico_ani, (0.5, 0.5)).is_err());

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_path = std::env::temp_dir().join(format!("cursor_codec_test_{stamp}.ani"));
        fs::write(&temp_path, &ani_source).unwrap();
        let (px, py) = path_hotspot_ratio(&temp_path).unwrap().unwrap();
        let _ = fs::remove_file(&temp_path);
        assert!((px - 7.0 / 31.0).abs() < 1e-12);
        assert!((py - 5.0 / 15.0).abs() < 1e-12);
    }

    #[test]
    fn legacy_ani_size_including_riff_header_preserves_playback_and_bounds() {
        let mut ani = build_ani(&[build_cur(&[(160, 160, 0, 0)]), build_cur(&[(32, 32, 3, 5)])]);
        let expected = parse_ani(&ani).unwrap().playback_steps();
        let full_size = ani.len() as u32;
        ani[4..8].copy_from_slice(&full_size.to_le_bytes());
        assert_eq!(parse_ani(&ani).unwrap().playback_steps(), expected);
        ani.pop();
        assert!(parse_ani(&ani).is_err());
    }

    #[test]
    fn ani_validation_rejects_malformed_containers_and_metadata() {
        assert!(parse_ani(b"RIFF\x04\x00\x00\x00ACON").is_err()); // missing anih
        assert!(parse_ani(b"NOTR\x04\x00\x00\x00ACON").is_err());

        let valid = build_ani(&[build_cur(&[(32, 32, 0, 0)])]);

        // Declared frame count mismatch
        let mut frame_mismatch = valid.clone();
        let anih_pos = frame_mismatch
            .windows(4)
            .position(|w| w == b"anih")
            .unwrap()
            + 8;
        frame_mismatch[anih_pos + 4..anih_pos + 8].copy_from_slice(&2u32.to_le_bytes());
        assert!(parse_ani(&frame_mismatch).is_err());

        // Zero steps
        let mut zero_steps = valid.clone();
        zero_steps[anih_pos + 8..anih_pos + 12].copy_from_slice(&0u32.to_le_bytes());
        assert!(parse_ani(&zero_steps).is_err());

        // Non-icon flag
        let mut non_icon = valid.clone();
        non_icon[anih_pos + 32..anih_pos + 36].copy_from_slice(&0u32.to_le_bytes());
        assert!(parse_ani(&non_icon).is_err());

        // Sequence index out of range
        let mut bad_seq = valid.clone();
        let seq_pos = bad_seq.windows(4).position(|w| w == b"seq ").unwrap() + 8;
        bad_seq[seq_pos..seq_pos + 4].copy_from_slice(&9u32.to_le_bytes());
        assert!(parse_ani(&bad_seq).is_err());

        // Rate length mismatch
        let mut bad_rate = valid.clone();
        let rate_pos = bad_rate.windows(4).position(|w| w == b"rate").unwrap();
        bad_rate[rate_pos + 4..rate_pos + 8].copy_from_slice(&8u32.to_le_bytes());
        assert!(parse_ani(&bad_rate).is_err());

        // Odd chunk missing padding byte
        let mut odd_no_pad = valid;
        odd_no_pad.pop();
        assert!(parse_ani(&odd_no_pad).is_err());
    }
}
