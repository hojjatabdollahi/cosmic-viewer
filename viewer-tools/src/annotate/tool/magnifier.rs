// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    SampleSource, ToolOperation,
    renderer::{build_path, stroke_on_image},
};
use cosmic::{
    Renderer,
    iced::widget::canvas::{Frame, Path, Stroke},
    iced::{Color, Point, Rectangle, Size},
};
use image::{DynamicImage, RgbaImage};
use std::any::Any;
use tiny_skia::LineCap;

/// Smallest loupe worth drawing, in operation units.
pub const MIN_RADIUS: f32 = 12.0;
/// Smallest circle worth magnifying, in operation units.
pub const MIN_SOURCE_RADIUS: f32 = 4.0;
/// A new loupe's radius, in operation units.
pub const DEFAULT_RADIUS: f32 = 80.0;

/// A circular loupe showing a circle of the picture from elsewhere, enlarged.
/// The source circle marks what is shown, a line ties the two together, and
/// the zoom is the ratio of their radii.
#[derive(Debug, Clone)]
pub struct MagnifierOperation {
    /// What is magnified.
    pub source: Point,
    pub source_radius: f32,
    /// Where it is shown.
    pub center: Point,
    pub radius: f32,
    pub color: Color,
    pub ring_width: f32,
}

impl MagnifierOperation {
    #[must_use]
    pub fn new(source: Point, center: Point, zoom: f32, color: Color) -> Self {
        let mut loupe = Self {
            source,
            source_radius: DEFAULT_RADIUS,
            center,
            radius: DEFAULT_RADIUS,
            color,
            ring_width: 3.0,
        };
        loupe.set_zoom(zoom);
        loupe
    }

    #[must_use]
    pub const fn center(&self) -> Point {
        self.center
    }

    #[must_use]
    pub const fn radius(&self) -> f32 {
        self.radius
    }

    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.radius / self.source_radius
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.set_source_radius(self.radius / zoom.max(1.0));
    }

    pub fn set_geometry(&mut self, center: Point, radius: f32) {
        self.center = center;
        self.radius = radius.max(MIN_RADIUS);
        self.set_source_radius(self.source_radius);
    }

    pub fn set_source(&mut self, source: Point) {
        self.source = source;
    }

    pub fn set_source_radius(&mut self, radius: f32) {
        self.source_radius = radius.clamp(MIN_SOURCE_RADIUS, self.radius);
    }

    fn connector(&self) -> Option<(Point, Point)> {
        let distance = self.source.distance(self.center);
        if distance <= self.source_radius + self.radius {
            return None;
        }
        let unit = Point::new(
            (self.center.x - self.source.x) / distance,
            (self.center.y - self.source.y) / distance,
        );
        Some((
            Point::new(
                unit.x.mul_add(self.source_radius, self.source.x),
                unit.y.mul_add(self.source_radius, self.source.y),
            ),
            Point::new(
                unit.x
                    .mul_add(-(self.radius + self.ring_width), self.center.x),
                unit.y
                    .mul_add(-(self.radius + self.ring_width), self.center.y),
            ),
        ))
    }

    fn mark_width(&self) -> f32 {
        (self.ring_width / 2.0).max(1.0)
    }

    fn ring_radius(&self) -> f32 {
        self.radius + self.ring_width / 2.0
    }

    /// The enlarged pixels, and the operation-space box they fill.
    // reason: the loupe is a few hundred pixels across, so every cast is in range.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn loupe(&self, source: &SampleSource<'_>) -> Option<(RgbaImage, Rectangle)> {
        let radius = self.radius;
        if radius < 1.0 {
            return None;
        }
        let source_px = source.to_pixels(self.source);
        let radius_px = radius * source.scale;
        let size = (radius_px * 2.0).ceil().max(1.0) as u32;
        let magnification = self.zoom().max(1.0);

        // The source pixels the loupe reaches, with a pixel of slack for the filter.
        let reach = radius_px / magnification + 1.0;
        let (picture, offset) = source.rendered(Rectangle::new(
            Point::new(source_px.x - reach, source_px.y - reach),
            Size::new(reach * 2.0, reach * 2.0),
        ));

        let mut out = RgbaImage::new(size, size);
        for py in 0..size {
            for px in 0..size {
                let dx = px as f32 + 0.5 - radius_px;
                let dy = py as f32 + 0.5 - radius_px;
                if dx.mul_add(dx, dy * dy) > radius_px * radius_px {
                    continue;
                }
                let sample = bilinear(
                    &picture,
                    source_px.x + dx / magnification - offset.x,
                    source_px.y + dy / magnification - offset.y,
                );
                out.put_pixel(px, py, sample);
            }
        }
        let bounds = Rectangle::new(
            Point::new(self.center.x - radius, self.center.y - radius),
            Size::new(radius * 2.0, radius * 2.0),
        );
        Some((out, bounds))
    }

    fn stroke(&self, frame: &mut Frame<Renderer>, path: &Path, width: f32, scale: f32) {
        frame.stroke(
            path,
            Stroke::default()
                .with_color(self.color)
                .with_width(width * scale),
        );
    }

    /// The loupe's ring, the source circle, and the line between them.
    fn draw_rings(&self, frame: &mut Frame<Renderer>, scale: f32) {
        if let Some((from, to)) = self.connector() {
            self.stroke(frame, &Path::line(from, to), self.mark_width(), scale);
        }
        self.stroke(
            frame,
            &Path::circle(self.source, self.source_radius),
            self.mark_width(),
            scale,
        );
        self.stroke(
            frame,
            &Path::circle(self.center, self.ring_radius()),
            self.ring_width,
            scale,
        );
    }
}

/// Sample `image` at a fractional position, clamped to its edges.
// reason: coordinates are clamped to the image before the cast, and image
// dimensions are far below f32's exact integer range.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn bilinear(image: &RgbaImage, x: f32, y: f32) -> image::Rgba<u8> {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return image::Rgba([0, 0, 0, 255]);
    }
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let p00 = image.get_pixel(x0, y0).0;
    let p10 = image.get_pixel(x1, y0).0;
    let p01 = image.get_pixel(x0, y1).0;
    let p11 = image.get_pixel(x1, y1).0;

    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = f32::from(p00[c]).mul_add(1.0 - fx, f32::from(p10[c]) * fx);
        let bottom = f32::from(p01[c]).mul_add(1.0 - fx, f32::from(p11[c]) * fx);
        out[c] = top.mul_add(1.0 - fy, bottom * fy).round().clamp(0.0, 255.0) as u8;
    }
    image::Rgba(out)
}

impl ToolOperation for MagnifierOperation {
    fn clone_boxed(&self) -> Box<dyn ToolOperation> {
        Box::new(self.clone())
    }

    fn draw(&self, frame: &mut Frame<Renderer>, _image_size: Size, scale: f32, _selected: bool) {
        self.draw_rings(frame, scale);
    }

    fn draw_sampled(
        &self,
        frame: &mut Frame<Renderer>,
        _image_size: Size,
        scale: f32,
        _selected: bool,
        source: Option<&SampleSource<'_>>,
    ) {
        if let Some((pixels, bounds)) = source.and_then(|source| self.loupe(source)) {
            for (image, bounds) in crate::tiled_images(&pixels, bounds) {
                frame.draw_image(bounds, image);
            }
        }
        self.draw_rings(frame, scale);
    }

    // reason: the loupe box is clamped to the image before the cast, and image
    // dimensions are far below f32's exact integer range.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn apply(&self, image: &mut DynamicImage) {
        let loupe = image
            .as_rgba8()
            .and_then(|rgba| self.loupe(&SampleSource::identity(rgba)));
        if let Some((pixels, bounds)) = loupe
            && let Some(rgba) = image.as_mut_rgba8()
        {
            let (w, h) = rgba.dimensions();
            let radius = bounds.width / 2.0;
            let x0 = bounds.x.floor();
            let y0 = bounds.y.floor();
            for (px, py, pixel) in pixels.enumerate_pixels() {
                let dx = px as f32 + 0.5 - radius;
                let dy = py as f32 + 0.5 - radius;
                if dx.mul_add(dx, dy * dy) > radius * radius {
                    continue;
                }
                let x = x0 + px as f32;
                let y = y0 + py as f32;
                if x >= 0.0 && y >= 0.0 && (x as u32) < w && (y as u32) < h {
                    rgba.put_pixel(x as u32, y as u32, *pixel);
                }
            }
        }

        let mut marks: Vec<(tiny_skia::Path, f32)> = Vec::new();
        if let Some((from, to)) = self.connector()
            && let Some(line) = build_path(|b| {
                b.move_to(from.x, from.y);
                b.line_to(to.x, to.y);
            })
        {
            marks.push((line, self.mark_width()));
        }
        if let Some(circle) =
            build_path(|b| b.push_circle(self.source.x, self.source.y, self.source_radius))
        {
            marks.push((circle, self.mark_width()));
        }
        if let Some(circle) =
            build_path(|b| b.push_circle(self.center.x, self.center.y, self.ring_radius()))
        {
            marks.push((circle, self.ring_width));
        }
        for (path, width) in &marks {
            stroke_on_image(image, path, self.color, *width, LineCap::Round);
        }
    }

    fn commit(&self) -> Option<Box<dyn ToolOperation>> {
        None
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    /// Both circles, and so the line between them.
    fn bounds(&self) -> Option<Rectangle> {
        let x0 = (self.center.x - self.radius).min(self.source.x - self.source_radius);
        let y0 = (self.center.y - self.radius).min(self.source.y - self.source_radius);
        let x1 = (self.center.x + self.radius).max(self.source.x + self.source_radius);
        let y1 = (self.center.y + self.radius).max(self.source.y + self.source_radius);
        Some(Rectangle::new(
            Point::new(x0, y0),
            Size::new(x1 - x0, y1 - y0),
        ))
    }

    fn hit_test(&self, point: Point, _selected: bool) -> bool {
        point.distance(self.center) <= self.radius
            || point.distance(self.source) <= self.source_radius
    }

    fn set_color(&mut self, color: Color) {
        self.color = color;
    }

    fn movable(&self) -> bool {
        true
    }

    fn translate(&mut self, dx: f32, dy: f32) {
        for point in [&mut self.source, &mut self.center] {
            point.x += dx;
            point.y += dy;
        }
    }

    fn transform_crop(&mut self, region: Rectangle) {
        self.translate(-region.x, -region.y);
    }

    fn transform_scale(&mut self, factor: f32) {
        for point in [&mut self.source, &mut self.center] {
            point.x *= factor;
            point.y *= factor;
        }
        self.source_radius *= factor;
        self.radius *= factor;
        self.ring_width *= factor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red channel encodes the x coordinate.
    #[allow(clippy::cast_possible_truncation)] // reason: test images are under 256 wide
    fn coord_image(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, _| {
            image::Rgba([x as u8, 0, 0, 255])
        }))
    }

    #[test]
    fn the_loupe_shows_the_source_circle_enlarged() {
        let mut image = coord_image(60, 60);
        // Source at (10, 10), loupe at (40, 40), twice the size.
        let mut loupe = MagnifierOperation::new(
            Point::new(10.0, 10.0),
            Point::new(40.0, 40.0),
            2.0,
            Color::TRANSPARENT,
        );
        loupe.set_geometry(Point::new(40.0, 40.0), 12.0);
        loupe.set_source_radius(6.0);
        assert_eq!(loupe.zoom(), 2.0);
        loupe.apply(&mut image);
        let rgba = image.as_rgba8().unwrap();
        // The loupe's center shows the source's center, and 4.5 to its right
        // shows 2.25 to the right of the source: x = 12.
        assert_eq!(rgba.get_pixel(40, 40)[0], 10);
        assert_eq!(rgba.get_pixel(44, 40)[0], 12);
        // The source area itself is untouched.
        assert_eq!(rgba.get_pixel(10, 10)[0], 10);
    }

    #[test]
    fn zoom_is_the_ratio_of_the_radii_and_the_source_never_exceeds_the_loupe() {
        let mut loupe =
            MagnifierOperation::new(Point::ORIGIN, Point::new(300.0, 0.0), 4.0, Color::BLACK);
        assert_eq!(loupe.source_radius, DEFAULT_RADIUS / 4.0);
        loupe.set_source_radius(1000.0);
        assert_eq!(loupe.source_radius, loupe.radius);
        assert_eq!(loupe.zoom(), 1.0);
        assert!(
            loupe.hit_test(Point::new(5.0, 0.0), false),
            "the source circle is part of it"
        );
        assert!(loupe.connector().is_some());
        loupe.set_source(Point::new(300.0, 0.0));
        assert!(
            loupe.connector().is_none(),
            "no line when the circles overlap"
        );
    }
}
