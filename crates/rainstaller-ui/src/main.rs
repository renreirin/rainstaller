#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action_dialog;
mod bridge;
mod caption;
mod controls;
mod game_header;
mod home;
mod inspector;
mod loadout_dialog;
mod menus;
mod mod_list;
mod mod_toolbar;
mod motion;
mod platform_win;
mod release_notes;
mod segmented;
mod settings;
mod sidebar;
mod state;
mod status_bar;
mod theme;
mod toasts;
mod update_dialog;
mod window;

use std::borrow::Cow;

use gpui_kit::{
    AppContext as _, AssetSource, Bounds, Result, SharedString, TaskExt as _, WindowBounds,
    WindowOptions, component::TitleBar, point, px, size,
};
use rainstaller_core::{CoreEngine, WorkArea, validate_window_bounds};

use crate::theme::BackdropMode;
use crate::window::RainstallerWindow;

const DEFAULT_WINDOW_WIDTH: f32 = 1160.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 760.0;
const MIN_WINDOW_WIDTH: f32 = 920.0;
const MIN_WINDOW_HEIGHT: f32 = 620.0;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        ArrowDownToLine,
        Blocks,
        Boxes,
        ClipboardPaste,
        Download,
        FolderCheck,
        Gamepad2,
        House,
        Import,
        Keyboard,
        Layers,
        ListFilter,
        Menu,
        Package,
        Pencil,
        Play,
        Puzzle,
        RotateCcw,
        Share2,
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

pub(crate) struct AppAssets;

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

pub(crate) fn has_updated_cli_flag<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .skip(1)
        .any(|arg| arg.as_ref() == "--updated")
}

fn main() -> anyhow::Result<()> {
    let launched_after_update = has_updated_cli_flag(std::env::args());
    let app = gpui_kit::application().with_assets(AppAssets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        theme::install_transparent_root(cx);
        state::bind_app_keys(cx);
        menus::bind_menu_keys(cx);

        let engine = match CoreEngine::new_default() {
            Ok(engine) => engine,
            Err(err) => {
                eprintln!("Rainstaller failed to initialize core engine: {err}");
                cx.quit();
                return;
            }
        };

        let initial_config = bridge::runtime()
            .block_on(engine.get_settings())
            .unwrap_or_default();
        let displays = cx.displays();
        let work_areas: Vec<WorkArea> = displays
            .iter()
            .map(|display| {
                let b = display.visible_bounds();
                WorkArea {
                    x: f32::from(b.origin.x),
                    y: f32::from(b.origin.y),
                    width: f32::from(b.size.width),
                    height: f32::from(b.size.height),
                }
            })
            .collect();
        let validated = initial_config.window_bounds.as_ref().and_then(|saved| {
            validate_window_bounds(saved, &work_areas, MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT)
        });
        let matched_display_id = validated.and_then(|b| {
            let cx_mid = b.x + b.width * 0.5;
            let cy_mid = b.y + b.height * 0.5;
            displays
                .iter()
                .zip(work_areas.iter())
                .find(|(_, wa)| {
                    cx_mid >= wa.x
                        && cx_mid <= wa.x + wa.width
                        && cy_mid >= wa.y
                        && cy_mid <= wa.y + wa.height
                })
                .map(|(display, _)| display.id())
        });
        let initial_bounds = validated
            .map(|b| {
                let rect = Bounds::new(point(px(b.x), px(b.y)), size(px(b.width), px(b.height)));
                if b.maximized {
                    WindowBounds::Maximized(rect)
                } else {
                    WindowBounds::Windowed(rect)
                }
            })
            .unwrap_or_else(|| {
                WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
                    cx,
                ))
            });
        let initial_backdrop = platform_win::resolve_supported_backdrop(BackdropMode::from(
            initial_config.backdrop_mode,
        ));

        let mut titlebar = TitleBar::title_bar_options();
        titlebar.title = Some("Rainstaller".into());
        let options = WindowOptions {
            window_bounds: Some(initial_bounds),
            display_id: matched_display_id,
            window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
            window_background: initial_backdrop.window_background(),
            titlebar: Some(titlebar),
            ..TitleBar::window_options()
        };

        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                RainstallerWindow::new(engine, initial_config, launched_after_update, window, cx)
            })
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
            IconName::ArrowUp,
            IconName::Blocks,
            IconName::Boxes,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::CircleAlert,
            IconName::CircleCheck,
            IconName::ClipboardPaste,
            IconName::Close,
            IconName::Download,
            IconName::Ellipsis,
            IconName::ExternalLink,
            IconName::FolderCheck,
            IconName::FolderOpen,
            IconName::Gamepad2,
            IconName::Globe,
            IconName::House,
            IconName::Import,
            IconName::Info,
            IconName::Keyboard,
            IconName::Layers,
            IconName::ListFilter,
            IconName::Menu,
            IconName::Minus,
            IconName::Package,
            IconName::Pencil,
            IconName::Play,
            IconName::Plus,
            IconName::Puzzle,
            IconName::RefreshCw,
            IconName::RotateCcw,
            IconName::Search,
            IconName::Settings,
            IconName::Share2,
            IconName::ShieldCheck,
            IconName::Sparkles,
            IconName::SunMoon,
            IconName::Trash,
            IconName::TriangleAlert,
            IconName::WifiOff,
            IconName::WindowClose,
            IconName::WindowMaximize,
            IconName::WindowMinimize,
            IconName::WindowRestore,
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

    #[test]
    fn has_updated_cli_flag_detects_flag_after_argv0_only() {
        assert!(!has_updated_cli_flag::<_, &str>([]));
        assert!(!has_updated_cli_flag(["Rainstaller.exe"]));
        assert!(!has_updated_cli_flag(["--updated"]));
        assert!(!has_updated_cli_flag(["Rainstaller.exe", "--updated=true"]));
        assert!(has_updated_cli_flag(["Rainstaller.exe", "--updated"]));
        assert!(has_updated_cli_flag([
            "Rainstaller.exe",
            "--other",
            "--updated"
        ]));
    }
}
