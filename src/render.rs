//! Rendering pages off the GUI thread, each at an exact size in physical pixels.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, Bounds, Pixels, RenderImage, Task, point, px, size};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};

use crate::deck::PageSize;

/// A page at an exact size in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    /// Zero-based page index.
    pub page: usize,
    /// Width in physical pixels.
    pub width: u16,
    /// Height in physical pixels.
    pub height: u16,
}

/// Where a page goes on screen, and the render that fills that spot 1:1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The page's rect in logical pixels. Its corners sit on physical pixel boundaries.
    pub rect: Bounds<Pixels>,
    /// The render to draw in `rect`.
    pub target: Target,
}

/// Fits page `index` of size `page` inside `area`, centered, on whole physical pixels,
/// for a window with `scale` physical pixels per logical pixel.
///
/// Returns `None` when the page or the area has no size.
pub fn place(index: usize, page: PageSize, area: Bounds<Pixels>, scale: f32) -> Option<Placement> {
    let corner = (
        f32::from(area.origin.x) * scale,
        f32::from(area.origin.y) * scale,
    );
    let room = (
        f32::from(area.size.width) * scale,
        f32::from(area.size.height) * scale,
    );
    if page.width <= 0.0 || page.height <= 0.0 || room.0 < 1.0 || room.1 < 1.0 {
        return None;
    }
    let fit = (room.0 / page.width).min(room.1 / page.height);
    // The tolerance keeps float error from costing an exact fit a pixel row.
    let pixels = |points: f32, room: f32| {
        (points * fit + 0.01)
            .floor()
            .min(room.floor())
            .clamp(1.0, f32::from(u16::MAX))
    };
    let (width, height) = (pixels(page.width, room.0), pixels(page.height, room.1));
    let left = (corner.0 + (room.0 - width) / 2.0).round();
    let top = (corner.1 + (room.1 - height) / 2.0).round();
    Some(Placement {
        rect: Bounds::new(
            point(px(left / scale), px(top / scale)),
            size(px(width / scale), px(height / scale)),
        ),
        target: Target {
            page: index,
            width: width as u16,
            height: height as u16,
        },
    })
}

/// A finished render, on its way from the worker.
pub type Rendered = (Target, Arc<RenderImage>);

/// The render worker of one deck, and the renders the windows want from it.
pub struct Renderer {
    requests: UnboundedSender<Vec<Target>>,
    wanted: Vec<Target>,
    images: HashMap<Target, Arc<RenderImage>>,
    /// The worker, which stops when the renderer is dropped.
    _worker: Task<()>,
}

impl Renderer {
    /// Starts a worker on gpui's background threads that renders pages of `pdf`.
    /// Its renders come out of the receiver, to hand to [`Renderer::receive`].
    pub fn new(pdf: Arc<Pdf>, cx: &App) -> (Self, UnboundedReceiver<Rendered>) {
        let (requests, jobs) = unbounded();
        let (done, results) = unbounded();
        let renderer = Self {
            requests,
            wanted: Vec::new(),
            images: HashMap::new(),
            _worker: cx.background_executor().spawn(work(pdf, jobs, done)),
        };
        (renderer, results)
    }

    /// Asks for `wanted`, most urgent first. This replaces the previous request,
    /// so the worker drops targets that are no longer wanted.
    /// Returns whether the request changed, so that renders no longer wanted can go.
    pub fn request(&mut self, wanted: Vec<Target>) -> bool {
        if wanted == self.wanted {
            return false;
        }
        let missing = wanted
            .iter()
            .copied()
            .filter(|target| !self.images.contains_key(target))
            .collect();
        self.wanted = wanted;
        // The worker only stops when this renderer is dropped.
        let _ = self.requests.unbounded_send(missing);
        true
    }

    /// Keeps a finished render if it is still wanted.
    pub fn receive(&mut self, (target, image): Rendered) {
        if self.wanted.contains(&target) {
            self.images.insert(target, image);
        }
    }

    /// The render for `target`. While it renders, a render of the same page at another size stands in.
    pub fn image(&self, target: Target) -> Option<Arc<RenderImage>> {
        self.images
            .get(&target)
            .or_else(|| {
                self.images
                    .iter()
                    .find(|(other, _)| other.page == target.page)
                    .map(|(_, image)| image)
            })
            .cloned()
    }

    /// Drops the renders no longer wanted, keeping a stand-in for each wanted page that is not ready.
    /// Call it outside any window's update: gpui frees a texture only in the windows not being updated.
    pub fn evict(&mut self, cx: &mut App) {
        let wanted = &self.wanted;
        let ready: Vec<usize> = wanted
            .iter()
            .filter(|target| self.images.contains_key(target))
            .map(|target| target.page)
            .collect();
        let mut gone = Vec::new();
        self.images.retain(|target, image| {
            let keep = wanted.contains(target)
                || (wanted.iter().any(|w| w.page == target.page) && !ready.contains(&target.page));
            if !keep {
                gone.push(image.clone());
            }
            keep
        });
        for image in gone {
            cx.drop_image(image, None);
        }
    }

    /// Frees every render's texture, for a renderer that is done.
    pub fn release(self, cx: &mut App) {
        for image in self.images.into_values() {
            cx.drop_image(image, None);
        }
    }
}

/// The worker loop: always serve the newest request, most urgent target first.
async fn work(
    pdf: Arc<Pdf>,
    mut jobs: UnboundedReceiver<Vec<Target>>,
    done: UnboundedSender<Rendered>,
) {
    while let Some(job) = jobs.next().await {
        // hayro's caches are not Send, and this task can move between threads at an await,
        // so they last for one batch of renders, between awaits.
        let pages = pdf.pages();
        let mut painter = Painter::new();
        let mut queue = VecDeque::from(job);
        loop {
            while let Ok(job) = jobs.try_recv() {
                queue = VecDeque::from(job);
            }
            let Some(target) = queue.pop_front() else {
                break;
            };
            let Some(page) = pages.get(target.page) else {
                continue;
            };
            let image = bgra(painter.paint(page, target), target);
            if done.unbounded_send((target, image)).is_err() {
                return;
            }
        }
    }
}

/// Swaps hayro's RGBA, opaque after the white clear, into the BGRA of gpui's `RenderImage`.
fn bgra(mut rgba: Vec<u8>, target: Target) -> Arc<RenderImage> {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer =
        image::RgbaImage::from_raw(u32::from(target.width), u32::from(target.height), rgba)
            .expect("the render has the target's size");
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

/// hayro's caches and buffers, reused across pages of one document.
struct Painter<'a> {
    cache: RenderCache<'a>,
    interpreter: InterpreterSettings,
    settings: RenderSettings,
    context: RenderContext,
    pixmap: Pixmap,
    resources: Resources,
}

impl<'a> Painter<'a> {
    fn new() -> Self {
        Self {
            cache: RenderCache::new(),
            interpreter: InterpreterSettings::default(),
            settings: RenderSettings::default(),
            context: RenderContext::new(1, 1),
            pixmap: Pixmap::new(1, 1),
            resources: Resources::default(),
        }
    }

    /// Renders `page` to fill `target` exactly, composited onto white. Returns RGBA bytes.
    fn paint(&mut self, page: &'a Page<'a>, target: Target) -> Vec<u8> {
        let (width, height) = page.render_dimensions();
        let transform = Affine::scale_non_uniform(
            f64::from(target.width) / f64::from(width),
            f64::from(target.height) / f64::from(height),
        ) * page.initial_transform(true).to_kurbo();
        self.context.reset_and_resize(target.width, target.height);
        render_into(
            page,
            &self.cache,
            &self.interpreter,
            &self.settings,
            &mut self.context,
            transform,
        );
        self.context.flush();
        self.pixmap.resize(target.width, target.height);
        // Typst pages have no background fill. Clearing to white keeps them off black.
        self.context.render_with(
            &mut self.pixmap,
            &mut self.resources,
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        self.pixmap.data_as_u8_slice().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Deck;

    fn page(width: f32, height: f32) -> PageSize {
        PageSize { width, height }
    }

    #[test]
    fn placement_snaps_to_physical_pixels() {
        let area = Bounds::new(point(px(10.3), px(20.7)), size(px(1000.0), px(700.0)));
        for scale in [1.0, 1.25, 1.5, 5.0 / 3.0, 2.0] {
            let placed = place(0, page(841.89, 473.563), area, scale).unwrap();
            let corner = [
                f32::from(placed.rect.origin.x) * scale,
                f32::from(placed.rect.origin.y) * scale,
            ];
            for c in corner {
                assert!(
                    (c - c.round()).abs() < 1e-3,
                    "scale {scale}: corner {corner:?}"
                );
            }
            let width = f32::from(placed.rect.size.width) * scale;
            let height = f32::from(placed.rect.size.height) * scale;
            assert!(
                (width - f32::from(placed.target.width)).abs() < 1e-3,
                "scale {scale}"
            );
            assert!(
                (height - f32::from(placed.target.height)).abs() < 1e-3,
                "scale {scale}"
            );
            let slack = px(1.0 / scale);
            assert!(
                placed.rect.origin.x >= area.origin.x - slack,
                "scale {scale}"
            );
            assert!(
                placed.rect.origin.y >= area.origin.y - slack,
                "scale {scale}"
            );
            assert!(placed.rect.right() <= area.right() + slack, "scale {scale}");
            assert!(
                placed.rect.bottom() <= area.bottom() + slack,
                "scale {scale}"
            );
        }
    }

    #[test]
    fn placement_keeps_the_aspect_ratio_and_centers() {
        let area = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1200.0)));
        let placed = place(3, page(841.89, 473.563), area, 1.0).unwrap();
        assert_eq!(
            placed.target,
            Target {
                page: 3,
                width: 1920,
                height: 1080
            }
        );
        assert_eq!(placed.rect.origin, point(px(0.0), px(60.0)));
    }

    #[test]
    fn placement_needs_a_size() {
        let flat = Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(100.0)));
        assert!(place(0, page(10.0, 10.0), flat, 1.0).is_none());
        let square = Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(100.0)));
        assert!(place(0, page(0.0, 10.0), square, 1.0).is_none());
    }

    #[test]
    fn every_fixture_page_renders_at_the_requested_size_onto_white() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/basic.pdf");
        let deck = Deck::open(&path, None).unwrap();
        let pages = deck.pdf.pages();
        let mut painter = Painter::new();
        for (index, page) in pages.iter().enumerate() {
            let target = Target {
                page: index,
                width: 320,
                height: 180,
            };
            let rgba = painter.paint(page, target);
            assert_eq!(rgba.len(), 320 * 180 * 4);
            let pixels = rgba.as_chunks::<4>().0;
            assert!(
                pixels.iter().any(|p| *p != pixels[0]),
                "page {index} is one flat color"
            );
            assert_eq!(
                pixels[pixels.len() - 1],
                [255, 255, 255, 255],
                "page {index} bottom-right corner"
            );
        }
    }

    #[test]
    fn a_render_reaches_gpui_as_bgra() {
        let target = Target {
            page: 0,
            width: 1,
            height: 1,
        };
        let image = bgra(vec![10, 20, 30, 255], target);
        assert_eq!(image.as_bytes(0), Some(&[30, 20, 10, 255][..]));
    }
}
