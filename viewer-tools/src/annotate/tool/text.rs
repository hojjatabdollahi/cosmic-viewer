// SPDX-License-Identifier: GPL-3.0-only

pub mod operation;
pub mod preview;

use cosmic::Renderer;
use cosmic::iced::advanced::graphics::text::{cosmic_text, font_system};
use cosmic::iced::alignment::Horizontal;
use cosmic::iced::widget::canvas::{Frame, Path, Stroke};
use cosmic::iced::{Color, Point, Rectangle, Size, Vector, font, mouse};
pub use operation::TextOperation;
pub use preview::TextPreview;
use std::collections::HashSet;
use std::sync::Mutex;

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
pub const TEXT_INSET: f32 = 6.0;

pub const BACKDROP_BORDER: f32 = 1.0;

/// Convert between an upright (reading-oriented) box and its axis-aligned image-space footprint
/// for `steps` clockwise quarter-turns. A 90°/270° turn swaps width/height about the box center;
/// 0°/180° leave the footprint unchanged. The mapping is its own inverse (two swaps cancel), so it
/// serves both directions - footprint->reading on re-edit and reading->footprint on commit.
#[must_use]
pub fn rotated_footprint(upright: Rectangle, steps: u8) -> Rectangle {
    if steps % 2 == 1 {
        let c = upright.center();
        Rectangle::new(
            Point::new(c.x - upright.height / 2.0, c.y - upright.width / 2.0),
            Size::new(upright.height, upright.width),
        )
    } else {
        upright
    }
}

/// # Panics
///
/// Panics if the intern table mutex is poisoned by a panic in another thread.
pub fn intern_str(s: &str) -> &'static str {
    let mut guard = INTERNED.lock().expect("intern table mutex poisoned");
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    set.insert(leaked);
    drop(guard);
    leaked
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextDragHandle {
    None,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Top,
    Bottom,
    Left,
    Right,
    Text,
}

impl TextDragHandle {
    #[must_use]
    pub const fn cursor(&self) -> mouse::Interaction {
        match self {
            Self::None => mouse::Interaction::Crosshair,
            Self::TopLeft | Self::BottomRight => mouse::Interaction::ResizingDiagonallyDown,
            Self::TopRight | Self::BottomLeft => mouse::Interaction::ResizingDiagonallyUp,
            Self::Top | Self::Bottom => mouse::Interaction::ResizingVertically,
            Self::Left | Self::Right => mouse::Interaction::ResizingHorizontally,
            Self::Text => mouse::Interaction::Text,
        }
    }

    /// The handle whose *visual* position equals this (logical) one after `steps` clockwise
    /// quarter-turns. Used to pick a resize cursor that matches the on-screen rotated box.
    #[must_use]
    pub const fn rotated(self, steps: u8) -> Self {
        let mut h = self;
        let mut i = 0;
        while i < steps % 4 {
            h = match h {
                Self::Top => Self::Right,
                Self::Right => Self::Bottom,
                Self::Bottom => Self::Left,
                Self::Left => Self::Top,
                Self::TopLeft => Self::TopRight,
                Self::TopRight => Self::BottomRight,
                Self::BottomRight => Self::BottomLeft,
                Self::BottomLeft => Self::TopLeft,
                other => other,
            };
            i += 1;
        }
        h
    }
}

pub const BORDER_WIDTH: f32 = 1.;

/// Quantize a 0.0..=1.0 color component to an 8-bit channel, rounding to nearest
/// and clamping so out-of-gamut inputs cannot wrap.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // reason: clamped to 0.0..=255.0 then rounded, in-range for u8
pub fn color_channel_u8(component: f32) -> u8 {
    (component * 255.0).round().clamp(0.0, 255.0) as u8
}

#[must_use]
pub const fn encode_align(align: cosmic_text::Align) -> u8 {
    match align {
        cosmic_text::Align::Center => 1,
        cosmic_text::Align::Right => 2,
        // Left and any future variant default to left alignment.
        _ => 0,
    }
}

#[must_use]
pub const fn decode_align(val: u8) -> cosmic_text::Align {
    match val {
        1 => cosmic_text::Align::Center,
        2 => cosmic_text::Align::Right,
        _ => cosmic_text::Align::Left,
    }
}
pub const MIN_BOX_WIDTH: f32 = 40.0;
pub const MIN_BOX_HEIGHT: f32 = 20.0;
pub const DEFAULT_BOX_WIDTH: f32 = 200.0;
pub const LINE_HEIGHT_FACTOR: f32 = 1.2;
pub const PT_TO_PX: f32 = 96.0 / 72.0;
pub const FONT_SIZE_PRESETS_PT: [f32; 11] = [
    12.0, 16.0, 20.0, 24.0, 32.0, 48.0, 64.0, 80.0, 96.0, 128.0, 256.0,
];
pub const FONT_SIZE_LABELS: [&str; 11] = [
    "12pt", "16pt", "20pt", "24pt", "32pt", "48pt", "64pt", "80pt", "96pt", "128pt", "256pt",
];
const DRAG_THRESHOLD: f32 = 5.0;

#[must_use]
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PT_TO_PX
}

/// The interface font's family, which is what a new label starts in.
#[must_use]
pub fn default_font_family() -> &'static str {
    match cosmic::font::default().family {
        font::Family::Name(name) => name,
        _ => "Fira Sans",
    }
}

/// Every installed font family, sorted. Falls back to the interface font when
/// the font system has nothing to offer.
///
/// # Panics
///
/// Panics if the shared font-system lock is poisoned.
#[must_use]
pub fn font_families() -> Vec<&'static str> {
    let mut font_sys = font_system().write().expect("Write font system");
    let unique: HashSet<String> = font_sys
        .raw()
        .db()
        .faces()
        .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
        .collect();
    drop(font_sys);
    let mut families: Vec<String> = unique.into_iter().collect();
    families.sort();
    if families.is_empty() {
        return vec![default_font_family()];
    }
    families.iter().map(|name| intern_str(name)).collect()
}

/// The styling a text label is typed with.
// reason: bold/italic/underline are independent rich-text attributes.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextFormat {
    pub font_family: &'static str,
    /// Size in pixels, not points.
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub alignment: Horizontal,
    pub backdrop: TextBackdrop,
}

impl Default for TextFormat {
    fn default() -> Self {
        Self {
            font_family: default_font_family(),
            font_size: pt_to_px(24.0),
            bold: false,
            italic: false,
            underline: false,
            alignment: Horizontal::Center,
            backdrop: TextBackdrop::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TextBackdrop {
    None,
    White,
    #[default]
    Black,
}

impl TextBackdrop {
    pub const ALL: [Self; 3] = [Self::None, Self::White, Self::Black];

    #[must_use]
    pub const fn fill(self) -> Option<Color> {
        let base = match self {
            Self::None => return None,
            Self::White => Color::WHITE,
            Self::Black => Color::BLACK,
        };
        Some(Color { a: 0.7, ..base })
    }
}

#[must_use]
pub fn backdrop_radius(font_size: f32) -> f32 {
    font_size * 0.25
}

#[must_use]
pub fn vertical_inset(height: f32, content_h: f32, inset: f32) -> f32 {
    inset + ((height - 2.0 * inset - content_h) / 2.0).max(0.0)
}

pub fn draw_backdrop(
    frame: &mut Frame<Renderer>,
    rect: Rectangle,
    backdrop: TextBackdrop,
    color: Color,
    font_size: f32,
    w: f32,
) {
    let Some(fill) = backdrop.fill() else {
        return;
    };
    let radius = backdrop_radius(font_size);
    frame.fill(
        &Path::rounded_rectangle(rect.position(), rect.size(), radius.into()),
        fill,
    );
    frame.stroke(
        &Path::rounded_rectangle(
            Point::new(rect.x + w / 2.0, rect.y + w / 2.0),
            Size::new((rect.width - w).max(0.0), (rect.height - w).max(0.0)),
            (radius - w / 2.0).max(0.0).into(),
        ),
        Stroke::default().with_color(color).with_width(w),
    );
}

impl TextFormat {
    /// Index into [`FONT_SIZE_PRESETS_PT`] of the current size, if it is a preset.
    #[must_use]
    pub fn size_index(&self) -> Option<usize> {
        FONT_SIZE_PRESETS_PT
            .iter()
            .position(|pt| (pt_to_px(*pt) - self.font_size).abs() < 0.01)
    }
}

/// A toggleable text attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextStyle {
    Bold,
    Italic,
    Underline,
}

/// What a key press did to a [`TextPreview`], and what the caller still has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOutcome {
    /// The key was not for the editor.
    Ignored,
    /// Handled. Nothing more to do.
    Consumed,
    /// The edit is finished. Commit the preview.
    Commit,
    /// Bold, italic or underline changed. Refresh any format controls.
    FormatChanged,
    /// Put this text on the clipboard.
    Copy(String),
    /// Read the clipboard and pass it to [`TextPreview::paste`].
    Paste,
}

#[must_use]
pub fn px_to_pt(px: f32) -> f32 {
    px / PT_TO_PX
}

#[derive(Debug, Clone)]
pub struct TextSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub color: Option<[f32; 4]>,
    pub font_size: Option<f32>,
    pub font_family: Option<&'static str>,
    pub align: Option<u8>,
}

pub type SpanLine<'a> = (String, Vec<&'a TextSpan>, Option<u8>);

#[must_use]
pub fn group_spans<'a>(spans: &'a [TextSpan]) -> Vec<SpanLine<'a>> {
    let mut lines: Vec<SpanLine<'a>> = vec![(String::new(), Vec::new(), None)];
    for span in spans {
        if span.text.is_empty() {
            lines.push((String::new(), Vec::new(), span.align));
        } else {
            // `lines` is seeded with one entry and never popped, so it is non-empty.
            let cur = lines.last_mut().expect("lines is never empty");
            cur.0.push_str(&span.text);
            if cur.2.is_none() {
                cur.2 = span.align;
            }
            cur.1.push(span);
        }
    }
    lines
}

#[must_use]
pub fn span_attrs<'a>(base: cosmic_text::Attrs<'a>, span: &TextSpan) -> cosmic_text::Attrs<'a> {
    let mut a = base
        .weight(if span.bold {
            cosmic_text::Weight::BOLD
        } else {
            cosmic_text::Weight::NORMAL
        })
        .style(if span.italic {
            cosmic_text::Style::Italic
        } else {
            cosmic_text::Style::Normal
        })
        .metadata(usize::from(span.underline));
    if let Some([r, g, b, alpha]) = span.color {
        a = a.color(cosmic_text::Color::rgba(
            color_channel_u8(r),
            color_channel_u8(g),
            color_channel_u8(b),
            color_channel_u8(alpha),
        ));
    }
    if let Some(fs) = span.font_size {
        a = a.metrics(cosmic_text::Metrics::new(fs, fs * LINE_HEIGHT_FACTOR));
    }
    if let Some(fam) = span.font_family {
        a = a.family(cosmic_text::Family::Name(fam));
    }
    a
}

#[must_use]
pub fn build_buffer_line(
    text: &str,
    attrs_list: cosmic_text::AttrsList,
    align: Option<u8>,
) -> cosmic_text::BufferLine {
    let mut line = cosmic_text::BufferLine::new(
        text,
        cosmic_text::LineEnding::default(),
        attrs_list,
        cosmic_text::Shaping::Advanced,
    );
    if let Some(a) = align {
        line.set_align(Some(decode_align(a)));
    }
    line
}

#[must_use]
pub fn content_height(buf: &cosmic_text::Buffer) -> f32 {
    buf.layout_runs()
        .fold(0.0, |h, run| (run.line_top + run.line_height).max(h))
}

#[must_use]
pub fn snap_font_size(target_px: f32) -> f32 {
    let target_pt = px_to_pt(target_px);
    let snapped_pt = FONT_SIZE_PRESETS_PT
        .iter()
        .copied()
        .min_by(|a, b| (a - target_pt).abs().total_cmp(&(b - target_pt).abs()))
        .unwrap_or(24.0);

    pt_to_px(snapped_pt)
}

/// `cosmic_text`'s 8-bit color as iced's.
#[must_use]
pub fn iced_color(c: cosmic_text::Color) -> Color {
    Color::from_rgba8(c.r(), c.g(), c.b(), f32::from(c.a()) / 255.0)
}

/// A line alignment as `cosmic_text` wants it.
#[must_use]
pub const fn ct_align(align: Horizontal) -> cosmic_text::Align {
    match align {
        Horizontal::Left => cosmic_text::Align::Left,
        Horizontal::Center => cosmic_text::Align::Center,
        Horizontal::Right => cosmic_text::Align::Right,
    }
}

/// Draw a laid-out buffer onto a canvas frame glyph by glyph, the way iced draws
#[allow(clippy::cast_precision_loss)]
pub fn draw_buffer(
    frame: &mut Frame<Renderer>,
    buffer: &cosmic_text::Buffer,
    origin: Point,
    default: Color,
) {
    use cosmic_text::Command;

    let mut font_sys = font_system().write().expect("Write font system");
    let mut swash = cosmic_text::SwashCache::new();
    for run in buffer.layout_runs() {
        let attrs_list = buffer.lines[run.line_i].attrs_list();
        for glyph in run.glyphs {
            let attrs = attrs_list.get_span(glyph.start);
            let color = attrs.color_opt.map_or(default, iced_color);
            let offset = Vector::new(
                origin.x + glyph.x + glyph.x_offset,
                origin.y + run.line_y + glyph.y_offset,
            );
            let key = glyph.physical((0.0, 0.0), 1.0).cache_key;
            if let Some(commands) = swash.get_outline_commands(font_sys.raw(), key) {
                let path = Path::new(|p| {
                    for command in commands {
                        match command {
                            Command::MoveTo(a) => p.move_to(Point::new(a.x, -a.y) + offset),
                            Command::LineTo(a) => p.line_to(Point::new(a.x, -a.y) + offset),
                            Command::CurveTo(a, b, c) => p.bezier_curve_to(
                                Point::new(a.x, -a.y) + offset,
                                Point::new(b.x, -b.y) + offset,
                                Point::new(c.x, -c.y) + offset,
                            ),
                            Command::QuadTo(a, b) => p.quadratic_curve_to(
                                Point::new(a.x, -a.y) + offset,
                                Point::new(b.x, -b.y) + offset,
                            ),
                            Command::Close => p.close(),
                        }
                    }
                });
                frame.fill(&path, color);
            } else {
                // Bitmap glyphs such as emoji have no outline: paint their pixels.
                let [r, g, b, a] = color.into_rgba8();
                swash.with_pixels(
                    font_sys.raw(),
                    key,
                    cosmic_text::Color::rgba(r, g, b, a),
                    |x, y, c| {
                        frame.fill_rectangle(
                            Point::new(x as f32, y as f32) + offset,
                            Size::new(1.0, 1.0),
                            iced_color(c),
                        );
                    },
                );
            }
            if attrs.metadata == 1 {
                let y = origin.y + run.line_top + run.line_height - 1.0;
                frame.stroke(
                    &Path::line(
                        Point::new(origin.x + glyph.x, y),
                        Point::new(origin.x + glyph.x + glyph.w, y),
                    ),
                    Stroke::default().with_color(color).with_width(1.0),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_size_is_a_preset() {
        assert!(TextFormat::default().size_index().is_some());
    }

    #[test]
    fn font_families_is_never_empty() {
        assert!(!font_families().is_empty());
    }
}
