#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)] // Consumed by RainstallerWindow in Tasks 10-11.
mod bridge;
mod spike_view;
#[allow(dead_code)] // Consumed by RainstallerWindow in Tasks 10-11.
mod state;
mod theme;

use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, WindowBounds, WindowOptions, component::TitleBar, px,
    size,
};

use crate::spike_view::SpikeView;
use crate::theme::BackdropMode;

fn main() -> anyhow::Result<()> {
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.run(|cx| {
        gpui_kit::init(cx);

        let bounds = Bounds::centered(None, size(px(1080.0), px(720.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(880.0), px(600.0))),
            window_background: BackdropMode::Mica.window_background(),
            titlebar: Some(TitleBar::title_bar_options()),
            ..TitleBar::window_options()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| SpikeView::new(window, cx))
        })
        .detach_and_log_err(cx);
    });

    Ok(())
}
