// SPDX-License-Identifier: GPL-3.0-only

use std::any::Any;

use super::{
    ShapeKind, arrow_segments, draw_shape, normalize_rect, polygon_vertices, star_vertices,
};
use crate::{
    ToolOperation,
    renderer::{build_path, fill_on_image, stroke_on_image},
    rotate::RotateDirection,
};
use cosmic::{
    Renderer,
    iced::widget::canvas::Frame,
    iced::{Color, Point, Rectangle, Size},
};
use image::DynamicImage;
use tiny_skia::{LineCap as SkiaLineCap, Rect};

#[derive(Debug, Clone)]
pub struct ShapeOperation {
    pub kind: ShapeKind,
    pub start: Point,
    pub end: Point,
    pub color: Color,
    pub width: f32,
}

impl ShapeOperation {
    #[must_use]
    pub const fn new(kind: ShapeKind, start: Point, end: Point, color: Color, width: f32) -> Self {
        Self {
            kind,
            start,
            end,
            color,
            width,
        }
    }
}

impl ShapeOperation {
    #[must_use]
    pub fn bounds(&self) -> Rectangle {
        normalize_rect(self.start, self.end)
    }

    #[must_use]
    pub fn hit_test(&self, point: Point, _selected: bool) -> bool {
        let b = self.bounds();
        let pad = self.width.max(4.0);
        Rectangle::new(
            Point::new(b.x - pad, b.y - pad),
            Size::new(b.width + pad * 2.0, b.height + pad * 2.0),
        )
        .contains(point)
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.start.x += dx;
        self.start.y += dy;
        self.end.x += dx;
        self.end.y += dy;
    }
}

impl ToolOperation for ShapeOperation {
    fn clone_boxed(&self) -> Box<dyn ToolOperation> {
        Box::new(self.clone())
    }

    fn transform_scale(&mut self, factor: f32) {
        for point in [&mut self.start, &mut self.end] {
            point.x *= factor;
            point.y *= factor;
        }
        self.width *= factor;
    }

    fn draw(&self, frame: &mut Frame<Renderer>, _image_size: Size, scale: f32, selected: bool) {
        draw_shape(
            self.kind, self.start, self.end, self.color, self.width, frame, scale, selected,
        );
    }

    fn apply(&self, image: &mut DynamicImage) {
        match self.kind {
            ShapeKind::Star | ShapeKind::Polygon => {
                let Some(path) = build_path(|pb| {
                    let verts = match self.kind {
                        ShapeKind::Star => star_vertices(self.start, self.end),
                        ShapeKind::Polygon => polygon_vertices(self.start, self.end, 6),
                        // outer arm already narrowed to Star | Polygon
                        _ => unreachable!(),
                    };
                    if let Some(first) = verts.first() {
                        pb.move_to(first.x, first.y);
                        for vert in &verts[1..] {
                            pb.line_to(vert.x, vert.y);
                        }
                        pb.close();
                    }
                }) else {
                    return;
                };
                fill_on_image(image, &path, self.color);
            }
            ShapeKind::Block => {
                if let Some(path) = build_path(|pb| {
                    let rect = normalize_rect(self.start, self.end);
                    if let Some(rect) = Rect::from_xywh(rect.x, rect.y, rect.width, rect.height) {
                        pb.push_rect(rect);
                    }
                }) {
                    fill_on_image(image, &path, self.color);
                }
            }
            ShapeKind::Arrow => {
                let segs = arrow_segments(self.start, self.end, self.width);
                // `segs[0]` is the shaft, shortened to the head base so the round cap stays hidden
                // and the filled head gives a sharp tip.
                if let Some(&(shaft_start, shaft_end)) = segs.first()
                    && let Some(shaft) = build_path(|pb| {
                        pb.move_to(shaft_start.x, shaft_start.y);
                        pb.line_to(shaft_end.x, shaft_end.y);
                    })
                {
                    stroke_on_image(image, &shaft, self.color, self.width, SkiaLineCap::Round);
                }
                if segs.len() >= 3 {
                    let tip = segs[1].1;
                    let left = segs[1].0;
                    let right = segs[2].0;
                    if let Some(head) = build_path(|pb| {
                        pb.move_to(tip.x, tip.y);
                        pb.line_to(left.x, left.y);
                        pb.line_to(right.x, right.y);
                        pb.close();
                    }) {
                        fill_on_image(image, &head, self.color);
                    }
                }
            }
            _ => {
                let Some(path) = build_path(|pb| match self.kind {
                    ShapeKind::Rectangle => {
                        let rect = normalize_rect(self.start, self.end);
                        if let Some(rect) = Rect::from_xywh(rect.x, rect.y, rect.width, rect.height)
                        {
                            pb.push_rect(rect);
                        }
                    }
                    ShapeKind::Ellipse => {
                        let rect = normalize_rect(self.start, self.end);
                        pb.push_oval(
                            Rect::from_xywh(rect.x, rect.y, rect.width, rect.height)
                                .unwrap_or_else(|| {
                                    Rect::from_xywh(0.0, 0.0, 1.0, 1.0)
                                        .expect("unit rect is always valid")
                                }),
                        );
                    }
                    ShapeKind::Line => {
                        pb.move_to(self.start.x, self.start.y);
                        pb.line_to(self.end.x, self.end.y);
                    }
                    // Star/Polygon/Arrow handled by the outer match arms
                    _ => unreachable!(),
                }) else {
                    return;
                };
                stroke_on_image(image, &path, self.color, self.width, SkiaLineCap::Round);
            }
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

    fn transform_rotate(&mut self, direction: RotateDirection, image_size: Size) {
        let (width, height) = (image_size.width, image_size.height);
        for point in [&mut self.start, &mut self.end] {
            let (x, y) = (point.x, point.y);

            *point = match direction {
                RotateDirection::Left => Point::new(y, width - x),
                RotateDirection::Right => Point::new(height - y, x),
            }
        }
    }

    fn transform_crop(&mut self, region: Rectangle) {
        for point in [&mut self.start, &mut self.end] {
            point.x -= region.x;
            point.y -= region.y;
        }
    }

    fn movable(&self) -> bool {
        true
    }

    fn hit_test(&self, point: Point, selected: bool) -> bool {
        Self::hit_test(self, point, selected)
    }

    fn translate(&mut self, dx: f32, dy: f32) {
        Self::translate(self, dx, dy);
    }

    fn bounds(&self) -> Option<Rectangle> {
        let mut b = Self::bounds(self);
        if self.kind.is_filled() {
            return Some(b);
        }
        if self.kind == ShapeKind::Arrow {
            let (mut x0, mut y0) = (b.x, b.y);
            let (mut x1, mut y1) = (b.x + b.width, b.y + b.height);
            for (p, q) in super::arrow_segments(self.start, self.end, self.width) {
                for v in [p, q] {
                    x0 = x0.min(v.x);
                    y0 = y0.min(v.y);
                    x1 = x1.max(v.x);
                    y1 = y1.max(v.y);
                }
            }
            b = Rectangle::new(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0));
        }
        let pad = self.width / 2.0;
        Some(Rectangle::new(
            Point::new(b.x - pad, b.y - pad),
            Size::new(pad.mul_add(2.0, b.width), pad.mul_add(2.0, b.height)),
        ))
    }

    fn set_color(&mut self, color: Color) {
        self.color = color;
    }

    fn set_annotation_stroke(&mut self, stroke: f32) {
        self.width = stroke;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, RgbaImage};

    #[test]
    fn block_fills_its_rectangle() {
        let mut image = DynamicImage::ImageRgba8(RgbaImage::new(20, 20));
        ShapeOperation::new(
            ShapeKind::Block,
            Point::new(5.0, 5.0),
            Point::new(15.0, 15.0),
            Color::WHITE,
            2.0,
        )
        .apply(&mut image);
        let rgba = image.as_rgba8().unwrap();
        assert_eq!(rgba.get_pixel(10, 10).0[3], 255, "inside is painted");
        assert_eq!(rgba.get_pixel(2, 2).0[3], 0, "outside is untouched");
    }
}
