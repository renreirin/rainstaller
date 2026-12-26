#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action_dialog;
mod bridge;
mod game_header;
mod inspector;
mod mod_list;
mod mod_toolbar;
mod settings;
mod sidebar;
mod state;
mod theme;
mod window;

use std::borrow::Cow;

use gpui_kit::{
    AppContext as _, AssetSource, Bounds, Result, SharedString, TaskExt as _, WindowBounds,
    WindowOptions, component::TitleBar, px, size,
};
use rainstaller_core::CoreEngine;

use crate::theme::BackdropMode;
use crate::window::RainstallerWindow;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        ArrowDownToLine,
        Blocks,
        Boxes,
        Download,
        Droplets,
        FolderCheck,
        Gamepad2,
        Keyboard,
        Layers,
        Monitor,
        Package,
        Pencil,
        Puzzle,
        RotateCcw,
        ShieldCheck,
        Sparkles,
        SunMoon,
        Trash,
        WifiOff,
        Wrench,
    ]
);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Ok(Some(bytes)) = ExtraIcons.load(path) {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = ExtraIcons.list(path)?;
        for item in gpui_kit::assets::Assets.list(path)? {
            if !items.contains(&item) {
                items.push(item);
            }
        }
        Ok(items)
    }
}

fn main() -> anyhow::Result<()> {
    let app = gpui_kit::application().with_assets(AppAssets);
    app.run(|cx| {
        gpui_kit::init(cx);
        theme::install_transparent_root(cx);
        state::bind_app_keys(cx);

        let engine = match CoreEngine::new_default() {
            Ok(engine) => engine,
            Err(err) => {
                eprintln!("Rainstaller failed to initialize core engine: {err}");
                cx.quit();
                return;
            }
        };

        let bounds = Bounds::centered(None, size(px(1080.0), px(720.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(880.0), px(600.0))),
            window_background: BackdropMode::Mica.window_background(),
            titlebar: Some(TitleBar::title_bar_options()),
            ..TitleBar::window_options()
        };

        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| RainstallerWindow::new(engine, window, cx))
        })
        .detach_and_log_err(cx);
    });

    Ok(())
}
