#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action_dialog;
mod bridge;
mod caption;
mod controls;
mod diagnostics;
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
    AppContext as _, AssetSource, Bounds, Result, SharedString, WindowBounds, WindowOptions,
    component::TitleBar, point, px, size,
};
use rainstaller_core::{
    CoreEngine, WorkArea, validate_physical_rect, validate_window_bounds,
};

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
        Package,
        Pencil,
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
    diagnostics::install_panic_hook();
    let launched_after_update = has_updated_cli_flag(std::env::args());
    let app = gpui_kit::application().with_assets(AppAssets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.set_global(motion::icon::IconMotions::default());
        theme::install_transparent_root(cx);
        state::bind_app_keys(cx);
        menus::bind_menu_keys(cx);

        let engine = match CoreEngine::new_default() {
            Ok(engine) => engine,
            Err(err) => {
                diagnostics::report_fatal_startup_error(
                    "Failed to initialize core engine",
                    &err.to_string(),
                );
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
        let phys_work_areas = platform_win::enumerate_monitor_work_areas();
        let pending_placement = initial_config
            .window_bounds
            .and_then(|saved| saved.normal_rect.map(|rect| (rect, saved.maximized)))
            .filter(|(rect, _)| {
                validate_physical_rect(
                    *rect,
                    &phys_work_areas,
                    MIN_WINDOW_WIDTH as i32,
                    MIN_WINDOW_HEIGHT as i32,
                )
            });
        let initial_bounds = validated
            .map(|b| {
                let rect = Bounds::new(point(px(b.x), px(b.y)), size(px(b.width), px(b.height)));
                // When Win32 two-pass `SetWindowPlacement` will restore placement inside
                // `RainstallerWindow::new`, avoid queuing a racing `ShowWindowAsync(SW_MAXIMIZE)`.
                if b.maximized && pending_placement.is_none() {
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

        let open_task = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                RainstallerWindow::new(
                    engine,
                    initial_config,
                    launched_after_update,
                    pending_placement,
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |cx| {
            if let Err(err) = open_task.await {
                diagnostics::report_fatal_startup_error(
                    "Failed to open main window",
                    &err.to_string(),
                );
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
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
        use std::collections::HashMap;
        use std::path::{Path, PathBuf};

        fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
                .map(|e| e.expect("dir entry").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    collect_rs_files(&path, out);
                } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }

        // Replace comments and string literals with spaces (preserving newlines for line numbers).
        fn strip_comments_and_strings(src: &str) -> String {
            let b = src.as_bytes();
            let mut out = Vec::with_capacity(b.len());
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
                    while i < b.len() && b[i] != b'\n' {
                        out.push(b' ');
                        i += 1;
                    }
                    continue;
                }
                if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
                    let mut depth = 1usize;
                    out.extend_from_slice(b"  ");
                    i += 2;
                    while i < b.len() && depth > 0 {
                        if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
                            depth += 1;
                            out.extend_from_slice(b"  ");
                            i += 2;
                        } else if b[i] == b'*' && i + 1 < b.len() && b[i + 1] == b'/' {
                            depth -= 1;
                            out.extend_from_slice(b"  ");
                            i += 2;
                        } else {
                            out.push(if b[i] == b'\n' { b'\n' } else { b' ' });
                            i += 1;
                        }
                    }
                    continue;
                }
                if b[i] == b'\'' {
                    if i + 2 < b.len() && b[i + 1] != b'\\' && b[i + 2] == b'\'' {
                        out.extend_from_slice(b"   ");
                        i += 3;
                        continue;
                    }
                    if i + 3 < b.len() && b[i + 1] == b'\\' && b[i + 3] == b'\'' {
                        out.extend_from_slice(b"    ");
                        i += 4;
                        continue;
                    }
                }
                if b[i] == b'r' {
                    let mut j = i + 1;
                    let mut hashes = 0usize;
                    while j < b.len() && b[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    if j < b.len() && b[j] == b'"' {
                        let prev_is_ident =
                            i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
                        if !prev_is_ident {
                            out.resize(out.len() + (j - i + 1), b' ');
                            i = j + 1;
                            while i < b.len() {
                                if b[i] == b'"' {
                                    let mut k = i + 1;
                                    let mut matched = 0usize;
                                    while matched < hashes && k < b.len() && b[k] == b'#' {
                                        matched += 1;
                                        k += 1;
                                    }
                                    if matched == hashes {
                                        out.resize(out.len() + (k - i), b' ');
                                        i = k;
                                        break;
                                    }
                                }
                                out.push(if b[i] == b'\n' { b'\n' } else { b' ' });
                                i += 1;
                            }
                            continue;
                        }
                    }
                }
                if b[i] == b'"' {
                    out.push(b' ');
                    i += 1;
                    while i < b.len() {
                        if b[i] == b'\\' && i + 1 < b.len() {
                            out.push(b' ');
                            out.push(if b[i + 1] == b'\n' { b'\n' } else { b' ' });
                            i += 2;
                        } else if b[i] == b'"' {
                            out.push(b' ');
                            i += 1;
                            break;
                        } else {
                            out.push(if b[i] == b'\n' { b'\n' } else { b' ' });
                            i += 1;
                        }
                    }
                    continue;
                }
                out.push(b[i]);
                i += 1;
            }
            String::from_utf8(out).expect("valid utf8 after stripping")
        }

        let by_name: HashMap<String, IconName> = IconName::ALL
            .iter()
            .copied()
            .map(|icon| (format!("{icon:?}"), icon))
            .collect();

        let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_root, &mut files);
        assert!(
            !files.is_empty(),
            "expected Rust sources under {}",
            src_root.display()
        );

        let needle = "IconName::";
        let mut checked_count = 0usize;
        let mut failures = Vec::new();

        for file in files {
            let rel = file
                .strip_prefix(&src_root)
                .unwrap_or(&file)
                .display()
                .to_string();
            let raw = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
            let cleaned = strip_comments_and_strings(&raw);

            for (line_idx, line) in cleaned.lines().enumerate() {
                let mut rest = line;
                let mut offset = 0usize;
                while let Some(pos) = rest.find(needle) {
                    let abs_pos = offset + pos;
                    let prev_is_ident = abs_pos > 0
                        && line.as_bytes()[abs_pos - 1].is_ascii_alphanumeric()
                        || (abs_pos > 0 && line.as_bytes()[abs_pos - 1] == b'_');
                    let after = &rest[pos + needle.len()..];
                    let ident_len = after
                        .bytes()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                        .count();
                    if !prev_is_ident && ident_len > 0 {
                        let variant = &after[..ident_len];
                        let is_variant = variant
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_uppercase)
                            && variant != "ALL";
                        if is_variant {
                            checked_count += 1;
                            let line_no = line_idx + 1;
                            match by_name.get(variant) {
                                None => failures.push(format!(
                                    "unknown IconName::{variant} at {rel}:{line_no}"
                                )),
                                Some(&icon) => {
                                    let path = icon.path();
                                    match AppAssets.load(path.as_ref()) {
                                        Ok(Some(bytes)) => {
                                            let text = String::from_utf8_lossy(&bytes);
                                            if !text.contains("<svg") {
                                                failures.push(format!(
                                                    "IconName::{variant} ({path}) is not valid SVG at {rel}:{line_no}"
                                                ));
                                            }
                                        }
                                        Ok(None) => failures.push(format!(
                                            "missing asset for IconName::{variant} ({path}) at {rel}:{line_no}"
                                        )),
                                        Err(err) => failures.push(format!(
                                            "error loading IconName::{variant} ({path}) at {rel}:{line_no}: {err}"
                                        )),
                                    }
                                }
                            }
                        }
                    }
                    let advance = pos + needle.len() + ident_len;
                    offset += advance;
                    rest = &rest[advance..];
                }
            }
        }

        assert!(
            checked_count > 0,
            "source scan found zero IconName:: references"
        );
        assert!(
            failures.is_empty(),
            "unresolved UI icons:\n{}",
            failures.join("\n")
        );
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
