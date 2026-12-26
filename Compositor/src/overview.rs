use crate::state::NeuzotCompState;
use smithay::backend::renderer::{
    element::{
        surface::WaylandSurfaceRenderElement, utils::RescaleRenderElement, AsRenderElements,
    },
    gles::GlesRenderer,
};
use smithay::utils::{Logical, Rectangle};

pub type Preview = RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>;

fn grid(w: i32, h: i32, n: usize) -> impl Iterator<Item = Rectangle<i32, Logical>> {
    let cols = (n as f64).sqrt().ceil().max(1.) as i32;
    let rows = (n as i32 + cols - 1) / cols;
    let (cw, ch) = (w / cols, h / rows.max(1));
    (0..n as i32).map(move |i| {
        let row = i / cols;
        let count = cols.min(n as i32 - row * cols);
        Rectangle::new(
            (((w - count * cw) / 2 + i % cols * cw), row * ch).into(),
            (cw, ch).into(),
        )
    })
}

fn fit(
    cell: Rectangle<i32, Logical>,
    geo: Rectangle<i32, Logical>,
) -> (Rectangle<i32, Logical>, f64) {
    let (w, h) = (geo.size.w.max(1), geo.size.h.max(1));
    let scale = (cell.size.w as f64 / w as f64)
        .min(cell.size.h as f64 / h as f64)
        .min(1.)
        * 0.92;
    let x = cell.loc.x + (cell.size.w - (w as f64 * scale) as i32) / 2;
    let y = cell.loc.y + (cell.size.h - (h as f64 * scale) as i32) / 2;
    (
        Rectangle::new(
            (x, y).into(),
            ((w as f64 * scale) as i32, (h as f64 * scale) as i32).into(),
        ),
        scale,
    )
}

impl NeuzotCompState {
    fn tiles(
        &self,
    ) -> impl Iterator<Item = (&crate::state::ManagedWindow, Rectangle<i32, Logical>)> {
        let windows = self.workspaces.iter().flatten();
        windows.clone().zip(grid(
            self.output_size.w,
            self.output_size.h,
            windows.count(),
        ))
    }
    pub fn overview_hit(&self) -> Option<u64> {
        self.tiles()
            .find(|(win, r)| {
                fit(*r, win.window.geometry())
                    .0
                    .contains(self.pointer_location.to_i32_floor())
            })
            .map(|(win, _)| win.id)
    }
    pub fn previews(&self, renderer: &mut GlesRenderer) -> Vec<Preview> {
        let mut result = Vec::new();
        for (entry, cell) in self.tiles() {
            let geo = entry.window.geometry();
            let (bounds, scale) = fit(cell, geo);
            let (x, y) = (bounds.loc.x, bounds.loc.y);
            let origin = (x, y).into();
            let surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                entry.window.render_elements(
                    renderer,
                    (x - geo.loc.x, y - geo.loc.y).into(),
                    1.0.into(),
                    1.,
                );
            result.extend(
                surfaces
                    .into_iter()
                    .map(|s| Preview::from_element(s, origin, scale)),
            );
        }
        result
    }
}
#[test]
fn grid_centers_incomplete_row() {
    assert_eq!(grid(800, 600, 0).count(), 0);
    let cells: Vec<_> = grid(800, 600, 3).collect();
    assert_eq!(cells[2].loc.x, 200);
    assert_eq!(cells[2].loc.y, 300);
}
