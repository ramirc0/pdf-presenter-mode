//! A page on screen: its render on whole physical pixels, with its ink and the laser.

use std::sync::Arc;

use gpui::{
    Bounds, ContentMask, Corners, IntoElement, PaintQuad, PathBuilder, Pixels, Point, RenderImage,
    Styled, Window, canvas, fill, point, px, size,
};

use crate::look;
use crate::render::{Target, place};
use crate::stage::Stage;

/// The laser dot's radius, as a fraction of the slide's height.
const LASER_RADIUS: f32 = 0.008;

/// The ink's width, as a fraction of the slide's height.
const INK_WIDTH: f32 = 0.006;

/// A page fitted into a spot on screen.
pub struct Picture {
    /// Where the page goes, on whole physical pixels.
    pub rect: Bounds<Pixels>,
    /// The render it needs.
    pub target: Target,
    image: Option<Arc<RenderImage>>,
    ink: Vec<Vec<Point<f32>>>,
    laser: Option<Point<f32>>,
}

impl Picture {
    /// Page `page` of `stage`, if the deck has it, fitted into `area` of a window with `scale`
    /// physical pixels per logical pixel. It shows the laser when `with_laser` is set.
    /// Until its render arrives, a render of the same page at another size stands in.
    pub fn of(
        stage: &Stage,
        page: Option<usize>,
        area: Bounds<Pixels>,
        scale: f32,
        with_laser: bool,
    ) -> Option<Self> {
        let page = page.filter(|&page| page < stage.pages().len())?;
        let placed = place(page, stage.pages()[page], area, scale)?;
        Some(Self {
            rect: placed.rect,
            target: placed.target,
            image: stage.image(placed.target),
            ink: stage
                .ink_on(page)
                .map(|stroke| stroke.points.clone())
                .collect(),
            laser: stage.laser().filter(|_| with_laser),
        })
    }

    /// Where `at`, in window coordinates, falls on the page, as fractions of its width and height.
    pub fn fraction(rect: Bounds<Pixels>, at: Point<Pixels>) -> Point<f32> {
        point(
            (at.x - rect.origin.x) / rect.size.width,
            (at.y - rect.origin.y) / rect.size.height,
        )
    }

    /// The window coordinates of the spot `at`, in fractions of the page's size.
    fn spot(&self, at: Point<f32>) -> Point<Pixels> {
        point(
            self.rect.origin.x + self.rect.size.width * at.x,
            self.rect.origin.y + self.rect.size.height * at.y,
        )
    }

    fn paint(&self, window: &mut Window) {
        if let Some(image) = &self.image
            && let Err(err) = window.paint_image(
                self.rect,
                self.rect,
                Corners::default(),
                image.clone(),
                0,
                false,
            )
        {
            log::warn!("cannot draw page {}: {err:#}", self.target.page + 1);
        }
        let height = self.rect.size.height;
        let mask = Some(ContentMask { bounds: self.rect });
        window.with_content_mask(mask, |window| {
            for line in self.ink.iter().filter(|line| line.len() > 1) {
                let mut path = PathBuilder::stroke(height * INK_WIDTH);
                path.move_to(self.spot(line[0]));
                for &at in &line[1..] {
                    path.line_to(self.spot(at));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, look::laser());
                }
            }
            if let Some(at) = self.laser {
                let radius = height * LASER_RADIUS;
                let center = self.spot(at);
                let halo = radius * 2.0;
                window.paint_quad(fill(circle(center, halo), look::halo()).corner_radii(halo));
                window.paint_quad(fill(circle(center, radius), look::laser()).corner_radii(radius));
            }
        });
    }
}

/// The square around a circle of `radius` at `center`.
fn circle(center: Point<Pixels>, radius: Pixels) -> Bounds<Pixels> {
    Bounds::new(
        point(center.x - radius, center.y - radius),
        size(radius * 2.0, radius * 2.0),
    )
}

/// Paints `pictures` in order, then `lines`, such as the seams between panels.
pub fn paint(pictures: Vec<Picture>, lines: Vec<PaintQuad>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            for picture in &pictures {
                picture.paint(window);
            }
            for line in lines {
                window.paint_quad(line);
            }
        },
    )
    .absolute()
    .size_full()
}

/// A line `width` thick around the outside of `rect`, as four quads.
pub fn outline(rect: Bounds<Pixels>, width: Pixels, color: gpui::Rgba) -> [PaintQuad; 4] {
    let Bounds {
        origin,
        size: extent,
    } = rect;
    let wide = extent.width + width * 2.0;
    [
        fill(
            Bounds::new(point(origin.x - width, origin.y - width), size(wide, width)),
            color,
        ),
        fill(
            Bounds::new(
                point(origin.x - width, origin.y + extent.height),
                size(wide, width),
            ),
            color,
        ),
        fill(
            Bounds::new(
                point(origin.x - width, origin.y),
                size(width, extent.height),
            ),
            color,
        ),
        fill(
            Bounds::new(
                point(origin.x + extent.width, origin.y),
                size(width, extent.height),
            ),
            color,
        ),
    ]
}

/// A seam one pixel wide, from `from` along the length `length`, side by side or top to bottom.
pub fn seam(from: Point<Pixels>, length: Pixels, vertical: bool) -> PaintQuad {
    let extent = if vertical {
        size(px(1.0), length)
    } else {
        size(length, px(1.0))
    };
    fill(Bounds::new(from, extent), look::seam())
}
