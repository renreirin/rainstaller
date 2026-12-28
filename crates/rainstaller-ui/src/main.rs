#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action_dialog;
mod bridge;
mod controls;
mod game_header;
mod home;
mod inspector;
mod mod_list;
mod mod_toolbar;
mod segmented;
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
        House,
        Keyboard,
        Layers,
        Monitor,
        Package,
        Pencil,
        Play,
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

pub(crate) const APP_ICON_ASSET_PATH: &str = "rainstaller/appicon.png";
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/appicon-64.png");

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == APP_ICON_ASSET_PATH {
            return Ok(Some(Cow::Borrowed(APP_ICON_PNG)));
        }
        if let Ok(Some(bytes)) = ExtraIcons.load(path) {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = ExtraIcons.list(path)?;
        if APP_ICON_ASSET_PATH.starts_with(path) {
            items.push(APP_ICON_ASSET_PATH.into());
        }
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

        let bounds = Bounds::centered(None, size(px(1160.0), px(760.0)), cx);
        let mut titlebar = TitleBar::title_bar_options();
        titlebar.title = Some("Rainstaller".into());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(920.0), px(620.0))),
            window_background: BackdropMode::Mica.window_background(),
            titlebar: Some(titlebar),
            ..TitleBar::window_options()
        };

        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| RainstallerWindow::new(engine, window, cx))
        })
        .detach_and_log_err(cx);
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::assets::IconName;

    #[test]
    fn app_icon_asset_loads_and_lists() {
        let bytes = AppAssets
            .load(APP_ICON_ASSET_PATH)
            .expect("load app icon")
            .expect("app icon present");
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));

        let listed = AppAssets.list("rainstaller/").expect("list rainstaller/");
        assert!(listed.iter().any(|p| p.as_ref() == APP_ICON_ASSET_PATH));
    }

    #[test]
    fn all_used_icons_resolve_in_app_assets() {
        let used = [
            IconName::ArrowDownToLine,
            IconName::Blocks,
            IconName::Boxes,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::CircleAlert,
            IconName::CircleCheck,
            IconName::Close,
            IconName::Download,
            IconName::ExternalLink,
            IconName::FolderCheck,
            IconName::FolderOpen,
            IconName::Gamepad2,
            IconName::Globe,
            IconName::House,
            IconName::Info,
            IconName::Keyboard,
            IconName::Layers,
            IconName::Package,
            IconName::PanelLeft,
            IconName::Pencil,
            IconName::Play,
            IconName::Puzzle,
            IconName::RefreshCw,
            IconName::RotateCcw,
            IconName::Search,
            IconName::Settings,
            IconName::ShieldCheck,
            IconName::Sparkles,
            IconName::SunMoon,
            IconName::Trash,
            IconName::TriangleAlert,
            IconName::WifiOff,
            IconName::Wrench,
        ];
        for icon in used {
            let path = icon.path();
            let bytes = AppAssets
                .load(path.as_ref())
                .unwrap_or_else(|e| panic!("load {icon:?} ({path}): {e}"))
                .unwrap_or_else(|| panic!("missing {icon:?} ({path})"));
            let text = String::from_utf8_lossy(&bytes);
            assert!(text.contains("<svg"), "{icon:?} ({path}) is not svg");
        }
    }
}
