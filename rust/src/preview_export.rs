//! 方案预览截图导出：5 列布局、多角色动画合成与 GIF 输出。
//!
//! 迁移自 `ui_pages/scheme_page.py::exportPreviewScreenshot`。光标帧解码复用
//! [`crate::preview::load_preview`]，GIF 编码复用 `image` 自带的 GIF 编码器。
//! 文字渲染使用 `ab_glyph`（由调用方传入字体字节），不读写任何 Windows 系统状态。
//!
//! 该模块依赖 `crate::preview`，因此在 `lib.rs` 中应声明为
//! `#[cfg(feature = "preview")] pub mod preview_export;`，并确保 `ab_glyph`
//! 已加入 `Cargo.toml` 依赖。

use crate::preview::load_preview;
use ab_glyph::{Font, ScaleFont};
use image::codecs::gif::{GifEncoder, Repeat};
use image::imageops::{FilterType, crop_imm, overlay, resize};
use image::{Delay, Frame, Rgba, RgbaImage};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const COLUMNS: usize = 5;
const TILE_W: u32 = 168;
const TILE_H: u32 = 162;
const PADDING: u32 = 24;
const HEADER_H: u32 = 58;
const PREVIEW_W: u32 = 118;
const PREVIEW_H: u32 = 104;
const CARD_RADIUS: i64 = 12;
const MAX_ANIMATION_FRAMES: usize = 36;
const FRAME_DELAY_MS: u32 = 90;

const TITLE_SIZE: f32 = 24.0;
const LABEL_SIZE: f32 = 15.0;
const SMALL_SIZE: f32 = 11.0;

const PAGE_BG: [u8; 4] = [245, 250, 255, 255];
const TITLE_COLOR: [u8; 4] = [15, 23, 42, 255];
const SUBTITLE_COLOR: [u8; 4] = [100, 116, 139, 255];
const CARD_FILL: [u8; 4] = [255, 255, 255, 235];
const CARD_OUTLINE: [u8; 4] = [219, 234, 254, 255];
const LABEL_COLOR: [u8; 4] = [30, 41, 59, 255];
const PREVIEW_BG: [u8; 4] = [248, 250, 252, 255];

/// 单个待导出的鼠标角色资源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewExportResource {
    pub label: String,
    pub path: PathBuf,
}

/// 按 Windows 光标角色顺序，从 `scheme.json` 的 files 映射整理出导出资源列表。
pub fn resources_from_files(
    scheme_dir: &Path,
    files: &BTreeMap<String, String>,
) -> Vec<PreviewExportResource> {
    crate::cursor_apply::CURSOR_ROLES
        .iter()
        .filter_map(|role| {
            files
                .get(role.reg_name)
                .map(|relative| PreviewExportResource {
                    label: role.label.to_owned(),
                    path: scheme_dir.join(relative),
                })
        })
        .collect()
}

/// 将一组鼠标角色资源合成 5 列预览布局并编码为 GIF 动画。
///
/// `font_data` 为可选的 TrueType/OpenType 字体字节；未提供或无法解析时跳过文字绘制。
pub fn export_preview_gif<W: Write>(
    writer: W,
    theme: &str,
    resources: &[PreviewExportResource],
    font_data: Option<&[u8]>,
) -> io::Result<()> {
    if resources.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "没有可导出的鼠标指针资源。",
        ));
    }
    let loaded = resources
        .iter()
        .map(|resource| load_resource_frames(&resource.path))
        .collect::<io::Result<Vec<Vec<RgbaImage>>>>()?;
    let frames = render_preview_frames(theme, resources, font_data, &loaded)?;
    write_gif(writer, &frames, FRAME_DELAY_MS)
}

/// 将预览 GIF 写入指定路径；扩展名不是 `.gif` 时自动补全，并创建父目录。
pub fn export_preview_gif_to_path(
    target: &Path,
    theme: &str,
    resources: &[PreviewExportResource],
    font_data: Option<&[u8]>,
) -> io::Result<()> {
    let mut target = target.to_path_buf();
    let is_gif = target
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"));
    if !is_gif {
        target.set_extension("gif");
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(&target)?;
    export_preview_gif(io::BufWriter::new(file), theme, resources, font_data)
}

fn load_resource_frames(path: &Path) -> io::Result<Vec<RgbaImage>> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(ext.as_str(), "cur" | "ani" | "ico") {
        return Ok(load_preview(path)?
            .into_iter()
            .take(MAX_ANIMATION_FRAMES)
            .map(|frame| frame.into_buffer())
            .collect());
    }
    let image = image::open(path).map_err(io::Error::other)?.into_rgba8();
    Ok(vec![image])
}

fn render_preview_frames(
    theme: &str,
    resources: &[PreviewExportResource],
    font_data: Option<&[u8]>,
    loaded: &[Vec<RgbaImage>],
) -> io::Result<Vec<RgbaImage>> {
    if resources.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "没有可导出的鼠标指针资源。",
        ));
    }
    if resources.len() != loaded.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "资源数量与预览帧数量不一致。",
        ));
    }

    let rows = resources.len().div_ceil(COLUMNS);
    let width = PADDING * 2 + COLUMNS as u32 * TILE_W;
    let height = PADDING * 2 + HEADER_H + rows as u32 * TILE_H;
    let frame_count = loaded
        .iter()
        .map(|frames| frames.len())
        .max()
        .unwrap_or(1)
        .clamp(1, MAX_ANIMATION_FRAMES);

    let text = TextRenderer::new(font_data);
    let mut output = Vec::with_capacity(frame_count);

    for frame_index in 0..frame_count {
        let mut image = RgbaImage::from_pixel(width, height, Rgba(PAGE_BG));

        text.draw(
            &mut image,
            theme,
            TITLE_SIZE,
            PADDING as f32,
            PADDING as f32,
            TITLE_COLOR,
        );
        text.draw(
            &mut image,
            &format!("{} 个鼠标状态", resources.len()),
            SMALL_SIZE,
            PADDING as f32,
            (PADDING + 32) as f32,
            SUBTITLE_COLOR,
        );

        for (index, resource) in resources.iter().enumerate() {
            let frames = &loaded[index];
            if frames.is_empty() {
                continue;
            }
            let source = &frames[frame_index % frames.len()];
            let row = index / COLUMNS;
            let col = index % COLUMNS;
            let x = (PADDING + col as u32 * TILE_W) as i64;
            let y = (PADDING + HEADER_H + row as u32 * TILE_H) as i64;

            draw_rounded_rect(
                &mut image,
                x + 8,
                y + 8,
                x + TILE_W as i64 - 8,
                y + TILE_H as i64 - 8,
                CARD_RADIUS,
                CARD_FILL,
                CARD_OUTLINE,
            );

            let preview = preview_image(source);
            overlay(
                &mut image,
                &preview,
                x + (TILE_W as i64 - PREVIEW_W as i64) / 2,
                y + 20,
            );

            let label_width = text.measure(&resource.label, LABEL_SIZE);
            let label_x = x + ((TILE_W as i64 - label_width.ceil() as i64) / 2).max(10);
            text.draw(
                &mut image,
                &resource.label,
                LABEL_SIZE,
                label_x as f32,
                (y + 128) as f32,
                LABEL_COLOR,
            );
        }

        output.push(image);
    }

    Ok(output)
}

fn write_gif<W: Write>(writer: W, frames: &[RgbaImage], delay_ms: u32) -> io::Result<()> {
    let mut encoder = GifEncoder::new(writer);
    encoder
        .set_repeat(Repeat::Infinite)
        .map_err(io::Error::other)?;
    for image in frames {
        let frame = Frame::from_parts(image.clone(), 0, 0, Delay::from_numer_denom_ms(delay_ms, 1));
        encoder.encode_frame(frame).map_err(io::Error::other)?;
    }
    Ok(())
}

/// 把一帧光标图像缩放到 118x104 的预览卡片内，并叠加到不透明背景上。
fn preview_image(frame: &RgbaImage) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(PREVIEW_W, PREVIEW_H, Rgba(PREVIEW_BG));
    let Some((min_x, min_y, content_w, content_h)) = alpha_bounds(frame) else {
        return canvas;
    };
    if content_w == 0 || content_h == 0 {
        return canvas;
    }

    let margin = 8u32;
    let available = PREVIEW_W.min(PREVIEW_H).saturating_sub(margin * 2).max(1);
    let scale = (available as f32 / content_w as f32).min(available as f32 / content_h as f32);
    let target_w = (content_w as f32 * scale).round().max(1.0) as u32;
    let target_h = (content_h as f32 * scale).round().max(1.0) as u32;

    let content = crop_imm(frame, min_x, min_y, content_w, content_h).to_image();
    let scaled = resize(&content, target_w, target_h, FilterType::Lanczos3);
    let offset_x = (PREVIEW_W.saturating_sub(target_w) / 2) as i64;
    let offset_y = (PREVIEW_H.saturating_sub(target_h) / 2) as i64;
    overlay(&mut canvas, &scaled, offset_x, offset_y);
    canvas
}

fn alpha_bounds(image: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (width, height) = image.dimensions();
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] == 0 {
            continue;
        }
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + 1);
        max_y = max_y.max(y + 1);
    }
    if max_x <= min_x || max_y <= min_y {
        return None;
    }
    Some((min_x, min_y, max_x - min_x, max_y - min_y))
}

fn draw_rounded_rect(
    image: &mut RgbaImage,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    radius: i64,
    fill: [u8; 4],
    outline: [u8; 4],
) {
    for py in y0..=y1 {
        for px in x0..=x1 {
            if px < 0 || py < 0 || px >= image.width() as i64 || py >= image.height() as i64 {
                continue;
            }
            let sd = rounded_rect_sd(
                px as f32 + 0.5,
                py as f32 + 0.5,
                x0 as f32,
                y0 as f32,
                x1 as f32,
                y1 as f32,
                radius as f32,
            );
            let fill_alpha = clamp01(0.5 - sd) * (fill[3] as f32 / 255.0);
            let outline_alpha = clamp01(0.5 - sd.abs()) * (outline[3] as f32 / 255.0);
            blend_color(image, px as u32, py as u32, fill, fill_alpha);
            blend_color(image, px as u32, py as u32, outline, outline_alpha);
        }
    }
}

fn rounded_rect_sd(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> f32 {
    let cx = px.clamp(x0 + radius, x1 - radius);
    let cy = py.clamp(y0 + radius, y1 - radius);
    let dx = px - cx;
    let dy = py - cy;
    (dx * dx + dy * dy).sqrt() - radius
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn blend_color(image: &mut RgbaImage, x: u32, y: u32, color: [u8; 4], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let alpha = alpha.clamp(0.0, 1.0);
    let existing = image.get_pixel(x, y);
    let inv = 1.0 - alpha;
    let blended = [
        (color[0] as f32 * alpha + existing[0] as f32 * inv).round() as u8,
        (color[1] as f32 * alpha + existing[1] as f32 * inv).round() as u8,
        (color[2] as f32 * alpha + existing[2] as f32 * inv).round() as u8,
        (color[3] as f32 * alpha + existing[3] as f32 * inv).round() as u8,
    ];
    image.put_pixel(x, y, Rgba(blended));
}

struct TextRenderer<'a> {
    font: Option<ab_glyph::FontRef<'a>>,
}

impl<'a> TextRenderer<'a> {
    fn new(data: Option<&'a [u8]>) -> Self {
        Self {
            font: data.and_then(|bytes| ab_glyph::FontRef::try_from_slice(bytes).ok()),
        }
    }

    fn measure(&self, text: &str, size: f32) -> f32 {
        let Some(font) = self.font.as_ref() else {
            return 0.0;
        };
        let scaled = font.as_scaled(ab_glyph::PxScale::from(size));
        text.chars()
            .map(|ch| scaled.h_advance(font.glyph_id(ch)))
            .sum()
    }

    fn draw(&self, image: &mut RgbaImage, text: &str, size: f32, x: f32, y: f32, color: [u8; 4]) {
        let Some(font) = self.font.as_ref() else {
            return;
        };
        let scale = ab_glyph::PxScale::from(size);
        let scaled = font.as_scaled(scale);
        let baseline = y + scaled.ascent();
        let mut pen_x = x;
        for ch in text.chars() {
            let glyph_id = font.glyph_id(ch);
            let glyph = glyph_id.with_scale_and_position(scale, ab_glyph::point(pen_x, baseline));
            if let Some(outlined) = scaled.outline_glyph(glyph) {
                outlined.draw(|px, py, coverage| {
                    if coverage <= 0.0 || px >= image.width() || py >= image.height() {
                        return;
                    }
                    blend_color(image, px, py, color, coverage * (color[3] as f32 / 255.0));
                });
            }
            pen_x += scaled.h_advance(glyph_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifDecoder;
    use image::codecs::ico::IcoEncoder;
    use image::{AnimationDecoder, ExtendedColorType, ImageEncoder};
    use std::io::Cursor;

    fn solid_rgba(width: u32, height: u32, color: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(width, height, Rgba(color))
    }

    fn resource(label: &str, path: &str) -> PreviewExportResource {
        PreviewExportResource {
            label: label.to_owned(),
            path: PathBuf::from(path),
        }
    }

    fn content_pixel(image: &RgbaImage, index: usize) -> Rgba<u8> {
        let col = index % COLUMNS;
        let row = index / COLUMNS;
        let x = (PADDING + col as u32 * TILE_W + TILE_W / 2) as u32;
        let y = (PADDING + HEADER_H + row as u32 * TILE_H + TILE_H / 2) as u32;
        *image.get_pixel(x, y)
    }

    fn test_cur_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let pixels = std::iter::repeat(color)
            .take((width * height) as usize)
            .flatten()
            .collect::<Vec<u8>>();
        let mut cursor = Vec::new();
        IcoEncoder::new(&mut cursor)
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .unwrap();
        cursor[2] = 2; // 将 ICO 标记为 CUR
        cursor[10..14].fill(0); // CUR 热点设为 (0, 0)
        cursor
    }

    #[test]
    fn five_column_layout_uses_expected_canvas_size() {
        let loaded = [vec![solid_rgba(4, 4, [255, 0, 0, 255])]];
        let resources = [resource("正常选择", "unused.cur")];
        let output = render_preview_frames("测试方案", &resources, None, &loaded).unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].dimensions(), (888, 268));
    }

    #[test]
    fn multi_role_animation_combines_frames_with_modulo() {
        let loaded = [
            vec![
                solid_rgba(4, 4, [255, 0, 0, 255]),
                solid_rgba(4, 4, [0, 255, 0, 255]),
            ],
            vec![
                solid_rgba(4, 4, [0, 0, 255, 255]),
                solid_rgba(4, 4, [255, 255, 0, 255]),
                solid_rgba(4, 4, [0, 255, 255, 255]),
            ],
        ];
        let resources = [resource("A", "a.cur"), resource("B", "b.cur")];
        let output = render_preview_frames("测试", &resources, None, &loaded).unwrap();

        assert_eq!(output.len(), 3);
        assert_eq!(content_pixel(&output[0], 0), Rgba([255, 0, 0, 255]));
        assert_eq!(content_pixel(&output[0], 1), Rgba([0, 0, 255, 255]));
        assert_eq!(content_pixel(&output[1], 0), Rgba([0, 255, 0, 255]));
        assert_eq!(content_pixel(&output[1], 1), Rgba([255, 255, 0, 255]));
        assert_eq!(content_pixel(&output[2], 0), Rgba([255, 0, 0, 255]));
        assert_eq!(content_pixel(&output[2], 1), Rgba([0, 255, 255, 255]));
    }

    #[test]
    fn gif_output_roundtrips_animation_frames() {
        let loaded = [vec![
            solid_rgba(4, 4, [255, 0, 0, 255]),
            solid_rgba(4, 4, [0, 255, 0, 255]),
        ]];
        let resources = [resource("A", "unused.cur")];
        let frames = render_preview_frames("测试", &resources, None, &loaded).unwrap();

        let mut bytes = Vec::new();
        write_gif(&mut bytes, &frames, FRAME_DELAY_MS).unwrap();

        let decoder = GifDecoder::new(Cursor::new(bytes)).unwrap();
        let decoded = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].buffer().dimensions(), (888, 268));
        assert_eq!(decoded[1].buffer().dimensions(), (888, 268));
    }

    #[test]
    fn export_preview_gif_loads_cur_via_preview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("arrow.cur");
        std::fs::write(&path, test_cur_bytes(4, 4, [255, 0, 0, 255])).unwrap();
        let resources = [PreviewExportResource {
            label: "正常选择".to_owned(),
            path,
        }];

        let mut bytes = Vec::new();
        export_preview_gif(&mut bytes, "测试", &resources, None).unwrap();

        let decoder = GifDecoder::new(Cursor::new(bytes)).unwrap();
        let decoded = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].buffer().dimensions(), (888, 268));
    }
}
