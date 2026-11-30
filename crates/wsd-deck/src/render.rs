use std::error::Error;
use std::fmt;
use std::io::Cursor;
use std::time::Duration;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};
use image::codecs::gif::GifDecoder;
use image::imageops::FilterType;
use image::metadata::LoopCount;
use image::{AnimationDecoder, DynamicImage, Rgba, RgbaImage};
use resvg::tiny_skia::Pixmap;
use resvg::usvg;

use time::OffsetDateTime;
use wsd_core::{Color, KeyAppearance, TextPosition};

use crate::AnimationLoop;

const MIN_FRAME_DELAY: Duration = Duration::from_millis(16);

#[derive(Clone, Debug)]
pub struct RenderedFrame {
    pub image: RgbaImage,
    pub delay: Duration,
}

impl RenderedFrame {
    #[must_use]
    pub fn new(image: RgbaImage, delay: Duration) -> Self {
        Self {
            image,
            delay: delay.max(MIN_FRAME_DELAY),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RenderedAnimation {
    frames: Vec<RenderedFrame>,
    loop_mode: AnimationLoop,
}

impl RenderedAnimation {
    #[must_use]
    pub fn single(image: RgbaImage) -> Self {
        Self {
            frames: vec![RenderedFrame::new(image, MIN_FRAME_DELAY)],
            loop_mode: AnimationLoop::Count(1),
        }
    }

    pub fn frames(
        frames: Vec<RenderedFrame>,
        loop_mode: AnimationLoop,
    ) -> Result<Self, RenderError> {
        if frames.is_empty() {
            return Err(RenderError::EmptyAnimation);
        }
        Ok(Self { frames, loop_mode })
    }

    #[must_use]
    pub fn frame(&self, index: usize) -> &RenderedFrame {
        &self.frames[index.min(self.frames.len() - 1)]
    }

    #[must_use]
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    #[must_use]
    pub fn first(&self) -> &RenderedFrame {
        &self.frames[0]
    }

    #[must_use]
    pub fn loop_mode(&self) -> AnimationLoop {
        self.loop_mode
    }

    #[must_use]
    pub fn frame_index_at(&self, elapsed: Duration) -> Option<usize> {
        if self.frames.len() == 1 {
            return Some(0);
        }

        let cycle_nanos = self.frames.iter().fold(0_u128, |total, frame| {
            total.saturating_add(frame.delay.as_nanos())
        });
        if cycle_nanos == 0 {
            return Some(0);
        }

        let elapsed_nanos = elapsed.as_nanos();
        let completed_cycles = elapsed_nanos / cycle_nanos;
        if let AnimationLoop::Count(count) = self.loop_mode
            && completed_cycles >= u128::from(count)
        {
            return Some(self.frames.len() - 1);
        }

        let within_cycle = elapsed_nanos % cycle_nanos;
        let mut cursor = 0;
        for (index, frame) in self.frames.iter().enumerate() {
            cursor += frame.delay.as_nanos();
            if within_cycle < cursor {
                return Some(index);
            }
        }
        Some(self.frames.len() - 1)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum KeyMedia<'a> {
    Raster(&'a [u8]),
    Gif(&'a [u8]),
    Svg(&'a [u8]),
}

pub struct Renderer {
    font: FontRef<'static>,
}

impl Renderer {
    pub fn new() -> Result<Self, RenderError> {
        let font = FontRef::try_from_slice(fastframe_fonts::INTER)
            .map_err(|error| RenderError::InvalidFont(format!("{error:?}")))?;
        Ok(Self { font })
    }

    pub fn render(
        &self,
        width: u32,
        height: u32,
        appearance: &KeyAppearance,
        media: Option<KeyMedia<'_>>,
        status: Option<&str>,
    ) -> Result<RenderedAnimation, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::ZeroSize);
        }

        let status = status.map(resolve_live_status);
        match media {
            Some(KeyMedia::Gif(bytes)) => {
                self.render_gif(width, height, appearance, bytes, status.as_deref())
            }
            Some(KeyMedia::Raster(bytes)) => {
                let image = image::load_from_memory(bytes)?.to_rgba8();
                let frame =
                    self.render_frame(width, height, appearance, Some(&image), status.as_deref())?;
                Ok(RenderedAnimation::single(frame))
            }
            Some(KeyMedia::Svg(bytes)) => {
                let svg = std::str::from_utf8(bytes)?;
                let icon = render_svg(svg, width, height)?;
                let frame =
                    self.render_frame(width, height, appearance, Some(&icon), status.as_deref())?;
                Ok(RenderedAnimation::single(frame))
            }
            None => {
                let frame =
                    self.render_frame(width, height, appearance, None, status.as_deref())?;
                Ok(RenderedAnimation::single(frame))
            }
        }
    }

    pub fn render_touchstrip<'a>(
        &self,
        width: u32,
        height: u32,
        segments: &[(&KeyAppearance, Option<KeyMedia<'a>>)],
    ) -> Result<RenderedFrame, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::ZeroSize);
        }
        if segments.is_empty() {
            return Err(RenderError::EmptyAnimation);
        }
        let mut output = RgbaImage::new(width, height);
        for (index, (appearance, media)) in segments.iter().enumerate() {
            let left = width as usize * index / segments.len();
            let right = width as usize * (index + 1) / segments.len();
            let segment_width = (right - left).max(1) as u32;
            let animation = self.render(
                segment_width,
                height,
                appearance,
                *media,
                appearance.live_status.as_deref(),
            )?;
            image::imageops::overlay(&mut output, &animation.first().image, left as i64, 0);
        }
        Ok(RenderedFrame::new(output, MIN_FRAME_DELAY))
    }

    fn render_gif(
        &self,
        width: u32,
        height: u32,
        appearance: &KeyAppearance,
        bytes: &[u8],
        status: Option<&str>,
    ) -> Result<RenderedAnimation, RenderError> {
        let decoder = GifDecoder::new(Cursor::new(bytes))?;
        let loop_mode = match decoder.loop_count() {
            LoopCount::Infinite => AnimationLoop::Infinite,
            LoopCount::Finite(count) => AnimationLoop::Count(count.get()),
        };
        let mut rendered = Vec::new();
        for frame in decoder.into_frames() {
            let frame = frame?;
            let delay = Duration::from(frame.delay());
            let base = frame.into_buffer();
            let frame = self.render_frame(width, height, appearance, Some(&base), status)?;
            rendered.push(RenderedFrame::new(frame, delay));
        }
        RenderedAnimation::frames(rendered, loop_mode)
    }

    fn render_frame(
        &self,
        width: u32,
        height: u32,
        appearance: &KeyAppearance,
        base: Option<&RgbaImage>,
        status: Option<&str>,
    ) -> Result<RgbaImage, RenderError> {
        let mut canvas = RgbaImage::from_pixel(width, height, rgba(appearance.background));
        if let Some(base) = base {
            let fitted = if base.dimensions() == (width, height) {
                base.clone()
            } else {
                DynamicImage::ImageRgba8(base.clone())
                    .resize_to_fill(width, height, FilterType::Lanczos3)
                    .to_rgba8()
            };
            image::imageops::overlay(&mut canvas, &fitted, 0, 0);
        }

        let icon_size = width.min(height).saturating_mul(45) / 100;
        if let Some(icon_name) = appearance.icon.as_deref() {
            let svg = lucide_icon(icon_name)?;
            let tinted = tint_svg(svg, appearance.text_color)?;
            let icon = render_svg(&tinted, icon_size, icon_size)?;
            let x = i64::from(width.saturating_sub(icon_size) / 2);
            let y = i64::from(height.saturating_sub(icon_size) / 2);
            image::imageops::overlay(&mut canvas, &icon, x, y);
        }

        if !appearance.title.is_empty() {
            self.draw_label(
                &mut canvas,
                &appearance.title,
                appearance.title_size as f32,
                appearance.text_color,
                appearance.title_position,
                appearance.outline,
            );
        }

        let status = status.or(appearance.live_status.as_deref());
        if let Some(status) = status.filter(|status| !status.is_empty()) {
            self.draw_label(
                &mut canvas,
                status,
                (appearance.title_size as f32 * 0.8).clamp(9.0, 14.0),
                appearance.text_color,
                TextPosition::Bottom,
                true,
            );
        }

        Ok(canvas)
    }

    fn draw_label(
        &self,
        canvas: &mut RgbaImage,
        text: &str,
        requested_size: f32,
        color: Color,
        position: TextPosition,
        outline: bool,
    ) {
        let requested_scale = PxScale::from(requested_size.max(1.0));
        let (scale, width, baseline) = self.label_layout(
            canvas.width(),
            canvas.height(),
            text,
            requested_scale,
            position,
        );
        let x = (canvas.width() as f32 - width) / 2.0;
        if outline {
            let shadow = Color {
                r: 0,
                g: 0,
                b: 0,
                a: 210,
            };
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                self.paint_text(canvas, text, scale, x + dx, baseline + dy, shadow);
            }
        }
        self.paint_text(canvas, text, scale, x, baseline, color);
    }

    fn label_layout(
        &self,
        width: u32,
        height: u32,
        text: &str,
        requested: PxScale,
        position: TextPosition,
    ) -> (PxScale, f32, f32) {
        let scaled_width = |scale: PxScale| {
            let scaled = self.font.as_scaled(scale);
            let mut width = 0.0;
            let mut previous: Option<GlyphId> = None;
            for character in text.chars() {
                let glyph = scaled.glyph_id(character);
                if let Some(previous) = previous {
                    width += scaled.kern(previous, glyph);
                }
                width += scaled.h_advance(glyph);
                previous = Some(glyph);
            }
            width
        };

        let available = width.saturating_sub(10).max(1) as f32;
        let requested_width = scaled_width(requested);
        let mut scale = requested;
        if requested_width > available {
            let ratio = available / requested_width;
            scale.x *= ratio;
            scale.y *= ratio;
        }
        let scaled = self.font.as_scaled(scale);
        let baseline = match position {
            TextPosition::Top => 6.0 + scaled.ascent(),
            TextPosition::Center => {
                height as f32 / 2.0 + (scaled.ascent() + scaled.descent()) / 2.0
            }
            TextPosition::Bottom => height as f32 - 7.0 - scaled.descent(),
        };
        (scale, scaled_width(scale), baseline)
    }

    fn paint_text(
        &self,
        canvas: &mut RgbaImage,
        text: &str,
        scale: PxScale,
        start_x: f32,
        baseline: f32,
        color: Color,
    ) {
        let scaled = self.font.as_scaled(scale);
        let mut x = start_x;
        let mut previous = None;
        for character in text.chars() {
            let id = scaled.glyph_id(character);
            if let Some(previous) = previous {
                x += scaled.kern(previous, id);
            }
            let glyph = id.with_scale_and_position(scale, point(x, baseline));
            if let Some(outlined) = self.font.outline_glyph(glyph) {
                // `draw` reports coordinates relative to the glyph's pixel bounds.
                let bounds = outlined.px_bounds();
                outlined.draw(|pixel_x, pixel_y, coverage| {
                    let x = bounds.min.x + pixel_x as f32;
                    let y = bounds.min.y + pixel_y as f32;
                    if x >= 0.0 && y >= 0.0 {
                        blend_pixel(canvas, x as u32, y as u32, color, coverage);
                    }
                });
            }
            x += scaled.h_advance(id);
            previous = Some(id);
        }
    }
}

pub fn resolve_live_status(status: &str) -> String {
    let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    match status.trim().to_ascii_lowercase().as_str() {
        "clock" | "{clock}" => format!("{:02}:{:02}", now.hour(), now.minute()),
        "date" | "{date}" => format!(
            "{:04}-{:02}-{:02}",
            now.year(),
            u8::from(now.month()),
            now.day()
        ),
        _ => status.to_owned(),
    }
}

fn lucide_icon(name: &str) -> Result<&'static [u8], RenderError> {
    fastframe_icons::lucide::ALL
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, bytes)| *bytes)
        .ok_or_else(|| RenderError::UnknownIcon(name.to_owned()))
}

fn tint_svg(svg: &[u8], color: Color) -> Result<String, RenderError> {
    let svg = std::str::from_utf8(svg)?;
    Ok(svg.replace(
        "#ffffff",
        &format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b),
    ))
}

fn render_svg(svg: &str, width: u32, height: u32) -> Result<RgbaImage, RenderError> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())?;
    let tree_size = tree.size();
    let scale_x = width as f32 / tree_size.width();
    let scale_y = height as f32 / tree_size.height();
    let mut pixmap =
        Pixmap::new(width, height).ok_or(RenderError::PixmapAllocation { width, height })?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );

    let mut image = RgbaImage::new(width, height);
    let (bytes, remainder) = pixmap.data().as_chunks::<4>();
    debug_assert!(remainder.is_empty());
    for (pixel, bytes) in image.pixels_mut().zip(bytes) {
        let alpha = bytes[3];
        if alpha == 0 {
            *pixel = Rgba([0, 0, 0, 0]);
            continue;
        }
        let unpremultiply = |channel: u8| {
            ((u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha)) as u8
        };
        *pixel = Rgba([
            unpremultiply(bytes[0]),
            unpremultiply(bytes[1]),
            unpremultiply(bytes[2]),
            alpha,
        ]);
    }
    Ok(image)
}

fn rgba(color: Color) -> Rgba<u8> {
    Rgba([color.r, color.g, color.b, color.a])
}

fn blend_pixel(canvas: &mut RgbaImage, x: u32, y: u32, color: Color, coverage: f32) {
    if x >= canvas.width() || y >= canvas.height() {
        return;
    }
    let alpha = (coverage.clamp(0.0, 1.0) * f32::from(color.a) / 255.0).clamp(0.0, 1.0);
    let pixel = canvas.get_pixel_mut(x, y);
    for channel in 0..3 {
        let old = f32::from(pixel[channel]);
        let new = f32::from([color.r, color.g, color.b][channel]);
        pixel[channel] = (new.mul_add(alpha, old * (1.0 - alpha))).round() as u8;
    }
    pixel[3] = 255;
}

#[derive(Debug)]
pub enum RenderError {
    ZeroSize,
    EmptyAnimation,
    InvalidFont(String),
    UnknownIcon(String),
    PixmapAllocation { width: u32, height: u32 },
    Image(image::ImageError),
    Svg(usvg::Error),
    Utf8(std::str::Utf8Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroSize => formatter.write_str("render dimensions must be greater than zero"),
            Self::EmptyAnimation => formatter.write_str("an animation must contain a frame"),
            Self::InvalidFont(error) => write!(formatter, "invalid bundled font: {error}"),
            Self::UnknownIcon(name) => write!(formatter, "unknown Lucide icon: {name}"),
            Self::PixmapAllocation { width, height } => {
                write!(formatter, "failed to allocate {width}x{height} SVG pixmap")
            }
            Self::Image(error) => write!(formatter, "failed to decode image: {error}"),
            Self::Svg(error) => write!(formatter, "failed to render SVG: {error}"),
            Self::Utf8(error) => write!(formatter, "SVG is not UTF-8: {error}"),
        }
    }
}

impl Error for RenderError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Image(error) => Some(error),
            Self::Svg(error) => Some(error),
            Self::Utf8(error) => Some(error),
            _ => None,
        }
    }
}

impl From<image::ImageError> for RenderError {
    fn from(error: image::ImageError) -> Self {
        Self::Image(error)
    }
}

impl From<usvg::Error> for RenderError {
    fn from(error: usvg::Error) -> Self {
        Self::Svg(error)
    }
}

impl From<std::str::Utf8Error> for RenderError {
    fn from(error: std::str::Utf8Error) -> Self {
        Self::Utf8(error)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use gif::{Frame, Repeat};

    use super::*;

    #[test]
    fn renders_lucide_text_and_background() {
        let renderer = Renderer::new().unwrap();
        let appearance = KeyAppearance {
            title: "Live".into(),
            icon: Some("plus".into()),
            background: Color {
                r: 20,
                g: 30,
                b: 40,
                a: 255,
            },
            ..KeyAppearance::default()
        };

        let animation = renderer
            .render(72, 72, &appearance, None, Some("REC"))
            .unwrap();
        let image = &animation.first().image;

        assert_eq!(image.dimensions(), (72, 72));
        assert_ne!(image.get_pixel(36, 36).0, [20, 30, 40, 255]);
    }

    #[test]
    fn paints_bottom_titles_at_their_baseline() {
        let renderer = Renderer::new().unwrap();
        let appearance = KeyAppearance {
            title: "Mic".into(),
            title_position: TextPosition::Bottom,
            background: Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            text_color: Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            ..KeyAppearance::default()
        };
        let animation = renderer.render(72, 72, &appearance, None, None).unwrap();
        let image = &animation.first().image;
        let lit_rows = (0..72)
            .filter(|&y| (0..72).any(|x| image.get_pixel(x, y).0[0] > 128))
            .collect::<Vec<_>>();

        assert!(!lit_rows.is_empty());
        assert!(lit_rows.iter().all(|&y| y >= 36), "{lit_rows:?}");
    }

    #[test]
    fn rejects_icons_not_in_fastframes_shared_set() {
        let renderer = Renderer::new().unwrap();
        let appearance = KeyAppearance {
            icon: Some("rocket-not-shared".into()),
            ..KeyAppearance::default()
        };
        assert!(matches!(
            renderer.render(72, 72, &appearance, None, None),
            Err(RenderError::UnknownIcon(_))
        ));
    }

    #[test]
    fn renders_every_gif_frame_with_its_delay() {
        let mut encoded = Vec::new();
        {
            let mut encoder =
                gif::Encoder::new(&mut encoded, 2, 2, &[255, 0, 0, 0, 255, 0]).unwrap();
            encoder.set_repeat(Repeat::Infinite).unwrap();
            let mut first = Frame::from_rgb(2, 2, &[255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0]);
            first.delay = 5;
            encoder.write_frame(&first).unwrap();
            let mut second = Frame::from_rgb(2, 2, &[0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0]);
            second.delay = 10;
            encoder.write_frame(&second).unwrap();
            encoder.into_inner().unwrap().flush().unwrap();
        }

        let renderer = Renderer::new().unwrap();
        let animation = renderer
            .render(
                16,
                16,
                &KeyAppearance::default(),
                Some(KeyMedia::Gif(&encoded)),
                None,
            )
            .unwrap();

        assert_eq!(animation.frame_count(), 2);
        assert_eq!(animation.frame(0).delay, Duration::from_millis(50));
        assert_eq!(animation.frame(1).delay, Duration::from_millis(100));
        assert_eq!(animation.loop_mode(), AnimationLoop::Infinite);
    }

    #[test]
    fn renders_equal_touchstrip_segments_into_one_frame() {
        let renderer = Renderer::new().unwrap();
        let left = KeyAppearance {
            title: "Left".into(),
            ..KeyAppearance::default()
        };
        let right = KeyAppearance {
            title: "Right".into(),
            ..KeyAppearance::default()
        };
        let frame = renderer
            .render_touchstrip(800, 100, &[(&left, None), (&right, None)])
            .unwrap();
        assert_eq!(frame.image.dimensions(), (800, 100));
    }

    #[test]
    fn resolves_clock_and_date_live_status_tokens() {
        assert_eq!(resolve_live_status("REC"), "REC");
        let clock = resolve_live_status("{clock}");
        assert_eq!(clock.len(), 5);
        assert_eq!(clock.as_bytes()[2], b':');
        let date = resolve_live_status("date");
        assert_eq!(date.len(), 10);
        assert_eq!(date.as_bytes()[4], b'-');
        assert_eq!(date.as_bytes()[7], b'-');
    }
}
