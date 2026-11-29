//! The overview: every slide in a grid. The selected one is outlined, and a click jumps to a slide.

use gpui::{
    AnyElement, Bounds, Entity, InteractiveElement, IntoElement, PaintQuad, Pixels, Stateful,
    StatefulInteractiveElement, Styled, div, point, px, size,
};

use crate::look;
use crate::picture::{Picture, outline};
use crate::stage::Stage;
use crate::talk::Action;

/// The overview's thumbnails, their outlines, and a clickable spot over each.
pub struct Grid {
    /// The thumbnails, in page order.
    pub pictures: Vec<Picture>,
    /// The outlines of the selected and the current slide.
    pub outlines: Vec<PaintQuad>,
    /// One clickable spot per thumbnail.
    pub spots: Vec<AnyElement>,
}

/// Lays every slide of `stage` out in a grid over `body`, in a window with `scale` physical pixels
/// per logical pixel. `selected` is the slide the keys have reached, and `margin` the gap between cells.
pub fn grid(
    stage: &Stage,
    handle: &Entity<Stage>,
    body: Bounds<Pixels>,
    scale: f32,
    selected: usize,
    margin: Pixels,
) -> Grid {
    let talk = stage.talk();
    let slides = talk.slides();
    let columns = talk.overview_columns();
    let cell = size(
        body.size.width / columns as f32,
        body.size.height / slides.div_ceil(columns) as f32,
    );
    let mut grid = Grid {
        pictures: Vec::new(),
        outlines: Vec::new(),
        spots: Vec::new(),
    };
    for page in 0..slides {
        let corner = point(
            body.origin.x + cell.width * (page % columns) as f32,
            body.origin.y + cell.height * (page / columns) as f32,
        );
        let area = Bounds::new(corner, cell).dilate(-margin);
        let Some(picture) = Picture::of(stage, Some(page), area, scale, false) else {
            continue;
        };
        let rect = picture.rect;
        if page == selected {
            grid.outlines.extend(outline(rect, px(3.0), look::warn()));
        } else if page == talk.slide() {
            grid.outlines
                .extend(outline(rect, px(2.0), look::selection()));
        }
        grid.spots
            .push(spot(rect, page, handle.clone()).into_any_element());
        grid.pictures.push(picture);
    }
    grid
}

/// A clickable spot over the thumbnail of `page` at `rect`, which jumps there.
fn spot(rect: Bounds<Pixels>, page: usize, stage: Entity<Stage>) -> Stateful<gpui::Div> {
    div()
        .id(("thumbnail", page))
        .absolute()
        .left(rect.origin.x)
        .top(rect.origin.y)
        .w(rect.size.width)
        .h(rect.size.height)
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            stage.update(cx, |stage, cx| stage.apply(Action::Pick(page), cx));
        })
}
