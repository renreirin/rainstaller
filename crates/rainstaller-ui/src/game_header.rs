use std::path::Path;

use gpui_kit::{
    Anchor, App, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::{Button as BaseButton, motion::transition},
    component::{ActiveTheme as _, Icon, h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px, relative,
};
use rainstaller_core::{CatalogSource, LaunchMode};

use crate::{
    controls::{self, Tone},
    menus::{FlyoutItem, MenuEntry},
    motion,
    state::{self, AppModel, OpsModel},
    theme,
    window::RainstallerWindow,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VanillaAction {
    DisableAll,
    Restore(usize),
}

impl VanillaAction {
    pub(crate) fn label(self) -> String {
        match self {
            Self::DisableAll => "Disable all".to_string(),
            Self::Restore(count) => format!("Restore ({count})"),
        }
    }

    pub(crate) fn context_menu_label(self) -> String {
        match self {
            Self::DisableAll => "Disable all mods".to_string(),
            Self::Restore(1) => "Restore 1 mod".to_string(),
            Self::Restore(count) => format!("Restore {count} mods"),
        }
    }
}

pub(crate) fn vanilla_button_action(
    enabled: usize,
    snapshot_count: usize,
) -> Option<VanillaAction> {
    if enabled > 0 {
        Some(VanillaAction::DisableAll)
    } else if snapshot_count > 0 {
        Some(VanillaAction::Restore(snapshot_count))
    } else {
        None
    }
}

pub(crate) fn play_button_tone(has_updates: bool) -> Tone {
    if has_updates {
        Tone::Plain
    } else {
        Tone::Accent
    }
}

pub(crate) fn copy_loadout_button_state(
    enabled_catalog_mods: usize,
    game_busy: bool,
    is_launching: bool,
) -> (bool, &'static str) {
    if is_launching {
        (true, "Wait for game launch to settle")
    } else if game_busy {
        (true, "Wait for active mod operation to finish")
    } else if enabled_catalog_mods == 0 {
        (true, "Enable at least one catalog mod to copy a loadout")
    } else {
        (false, "Copy loadout code")
    }
}

pub(crate) fn import_loadout_button_state(
    game_busy: bool,
    is_launching: bool,
) -> (bool, &'static str) {
    if is_launching {
        (true, "Wait for game launch to settle")
    } else if game_busy {
        (true, "Wait for active mod operation to finish")
    } else {
        (false, "Import loadout code")
    }
}

pub(crate) const HEADER_COMPACT_WIDTH: f32 = 840.0;

pub(crate) fn is_compact_header(content_width: f32) -> bool {
    content_width.is_finite() && content_width > 0.0 && content_width < HEADER_COMPACT_WIDTH
}

pub(crate) fn loadout_menu_trigger_state(
    game_busy: bool,
    is_launching: bool,
) -> (bool, &'static str) {
    if is_launching {
        (true, "Wait for game launch to settle")
    } else if game_busy {
        (true, "Wait for active mod operation to finish")
    } else {
        (false, "Copy or import a co-op loadout")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverflowMenuEntry {
    Refresh {
        disabled: bool,
    },
    Separator,
    LaunchOptions,
    OpenConfigFolder,
    CopyLoadout {
        disabled: bool,
    },
    ImportLoadout {
        disabled: bool,
    },
    Vanilla {
        action: VanillaAction,
        disabled: bool,
    },
}

pub(crate) fn overflow_menu_entries(
    has_game: bool,
    catalog_loading: bool,
    has_config_dir: bool,
    copy_loadout_disabled: bool,
    import_loadout_disabled: bool,
    vanilla_action: Option<VanillaAction>,
    vanilla_disabled: bool,
) -> Vec<OverflowMenuEntry> {
    let mut entries = vec![OverflowMenuEntry::Refresh {
        disabled: catalog_loading,
    }];
    if has_game {
        entries.push(OverflowMenuEntry::Separator);
        entries.push(OverflowMenuEntry::LaunchOptions);
        if has_config_dir {
            entries.push(OverflowMenuEntry::OpenConfigFolder);
            entries.push(OverflowMenuEntry::Separator);
        }
        entries.push(OverflowMenuEntry::CopyLoadout {
            disabled: copy_loadout_disabled,
        });
        entries.push(OverflowMenuEntry::ImportLoadout {
            disabled: import_loadout_disabled,
        });
        if let Some(action) = vanilla_action {
            entries.push(OverflowMenuEntry::Separator);
            entries.push(OverflowMenuEntry::Vanilla {
                action,
                disabled: vanilla_disabled,
            });
        }
    }
    entries
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayMenuEntry {
    Mode { mode: LaunchMode, checked: bool },
    Separator,
    LaunchOptions,
}

pub(crate) fn play_context_menu_entries(
    mode: LaunchMode,
    has_steam_app_id: bool,
) -> Vec<PlayMenuEntry> {
    let effective = if !has_steam_app_id && mode == LaunchMode::Steam {
        LaunchMode::Direct
    } else {
        mode
    };
    let mut entries = vec![PlayMenuEntry::Mode {
        mode: LaunchMode::Auto,
        checked: effective == LaunchMode::Auto,
    }];
    if has_steam_app_id {
        entries.push(PlayMenuEntry::Mode {
            mode: LaunchMode::Steam,
            checked: effective == LaunchMode::Steam,
        });
    }
    entries.push(PlayMenuEntry::Mode {
        mode: LaunchMode::Direct,
        checked: effective == LaunchMode::Direct,
    });
    entries.push(PlayMenuEntry::Separator);
    entries.push(PlayMenuEntry::LaunchOptions);
    entries
}

pub(crate) fn build_play_context_menu(
    view: Entity<RainstallerWindow>,
    game_id: String,
    cx: &App,
) -> Vec<FlyoutItem> {
    let (current_mode, has_steam_app_id) = {
        let app = view.read(cx).app.read(cx);
        let mode = app
            .config
            .game_launch_options
            .get(&game_id)
            .map(|o| o.mode)
            .unwrap_or_default();
        let has_steam = app
            .games()
            .iter()
            .find(|g| g.id == game_id)
            .is_some_and(|g| g.detect.steam_app_id.is_some_and(|id| id > 0));
        (mode, has_steam)
    };

    play_context_menu_entries(current_mode, has_steam_app_id)
        .into_iter()
        .map(|entry| match entry {
            PlayMenuEntry::Mode { mode, checked } => {
                let label = match mode {
                    LaunchMode::Auto => "Auto",
                    LaunchMode::Steam => "Steam",
                    LaunchMode::Direct => "Direct (.exe)",
                };
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new(label)
                        .checked(checked)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| this.set_game_launch_mode(gid, mode, cx));
                        }),
                )
            }
            PlayMenuEntry::Separator => FlyoutItem::Separator,
            PlayMenuEntry::LaunchOptions => {
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Launch options…")
                        .icon(IconName::Settings2)
                        .on_click(move |window, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| {
                                this.open_launch_options_dialog(gid, false, window, cx);
                            });
                        }),
                )
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GameContextMenuInput {
    pub can_play: bool,
    pub updates: usize,
    pub updating_all: bool,
    pub cancelling_update_all: bool,
    pub has_folder_path: bool,
    pub folder_verified: bool,
    pub has_config_dir: bool,
    pub game_busy: bool,
    pub is_launching: bool,
    pub game_locked: bool,
    pub enabled_catalog_mods: usize,
    pub vanilla_action: Option<VanillaAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GameContextMenuEntry {
    Play {
        disabled: bool,
    },
    LaunchOptions,
    UpdateAll {
        count: usize,
        disabled: bool,
    },
    CancelUpdate {
        disabled: bool,
    },
    Separator,
    OpenFolder {
        disabled: bool,
    },
    OpenConfigFolder,
    ChangeFolder {
        has_path: bool,
        disabled: bool,
    },
    CopyLoadout {
        disabled: bool,
    },
    ImportLoadout {
        disabled: bool,
    },
    Vanilla {
        action: VanillaAction,
        disabled: bool,
    },
}

pub(crate) fn game_context_menu_entries(input: &GameContextMenuInput) -> Vec<GameContextMenuEntry> {
    let mut entries = vec![
        GameContextMenuEntry::Play {
            disabled: !input.can_play,
        },
        GameContextMenuEntry::LaunchOptions,
    ];

    if input.updating_all {
        entries.push(GameContextMenuEntry::CancelUpdate {
            disabled: input.cancelling_update_all,
        });
    } else if input.updates > 0 {
        entries.push(GameContextMenuEntry::UpdateAll {
            count: input.updates,
            disabled: input.game_locked,
        });
    }

    entries.push(GameContextMenuEntry::Separator);
    entries.push(GameContextMenuEntry::OpenFolder {
        disabled: !input.folder_verified,
    });
    if input.has_config_dir {
        entries.push(GameContextMenuEntry::OpenConfigFolder);
    }
    entries.push(GameContextMenuEntry::ChangeFolder {
        has_path: input.has_folder_path,
        disabled: input.game_locked,
    });

    entries.push(GameContextMenuEntry::Separator);
    let (copy_disabled, _) = copy_loadout_button_state(
        input.enabled_catalog_mods,
        input.game_busy,
        input.is_launching,
    );
    let (import_disabled, _) = import_loadout_button_state(input.game_busy, input.is_launching);
    entries.push(GameContextMenuEntry::CopyLoadout {
        disabled: copy_disabled,
    });
    entries.push(GameContextMenuEntry::ImportLoadout {
        disabled: import_disabled,
    });
    if let Some(action) = input.vanilla_action {
        entries.push(GameContextMenuEntry::Vanilla {
            action,
            disabled: input.game_locked,
        });
    }
    entries
}

pub(crate) fn build_game_context_menu(
    view: Entity<RainstallerWindow>,
    game_id: String,
    cx: &App,
) -> Vec<FlyoutItem> {
    let (input, active_path, config_dir) = {
        let win = view.read(cx);
        let app = win.app.read(cx);
        let ops = win.ops.read(cx);
        let folder = app.folder_info(&game_id);
        let active_path = folder.active_path().map(Path::to_path_buf);
        let folder_verified = active_path.is_some() && folder.is_verified();
        let config_dir = folder_verified.then(|| folder.config_dir.clone()).flatten();
        let counts = app.counts_for_game(&game_id);
        let enabled_catalog_mods = app.enabled_catalog_mod_count(&game_id);
        let snapshot_count = app.vanilla_snapshot_count(&game_id);
        let input = GameContextMenuInput {
            can_play: app.can_play_game(&game_id, ops),
            updates: counts.updates,
            updating_all: ops.is_updating_all(&game_id),
            cancelling_update_all: ops.is_cancelling_update_all(&game_id),
            has_folder_path: active_path.is_some(),
            folder_verified,
            has_config_dir: config_dir.is_some(),
            game_busy: ops.has_active_game_op(&game_id),
            is_launching: ops.is_launching(&game_id),
            game_locked: ops.is_game_locked(&game_id),
            enabled_catalog_mods,
            vanilla_action: vanilla_button_action(counts.enabled, snapshot_count),
        };
        (input, active_path, config_dir)
    };

    let mut items = Vec::new();
    for entry in game_context_menu_entries(&input) {
        let item = match entry {
            GameContextMenuEntry::Play { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Play")
                        .icon(IconName::Play)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| this.launch_game(gid, cx));
                        }),
                )
            }
            GameContextMenuEntry::LaunchOptions => {
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Launch options…")
                        .icon(IconName::Settings2)
                        .on_click(move |window, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| {
                                this.open_launch_options_dialog(gid, false, window, cx);
                            });
                        }),
                )
            }
            GameContextMenuEntry::UpdateAll { count, disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new(format!("Update all ({count})"))
                        .icon(IconName::ArrowDownToLine)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| this.update_all(gid, cx));
                        }),
                )
            }
            GameContextMenuEntry::CancelUpdate { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Cancel update")
                        .icon(IconName::Close)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| this.cancel_update_all(gid, cx));
                        }),
                )
            }
            GameContextMenuEntry::Separator => FlyoutItem::Separator,
            GameContextMenuEntry::OpenFolder { disabled } => {
                let v = view.clone();
                let path = active_path.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Open game folder")
                        .icon(IconName::ExternalLink)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            if let Some(path) = path.clone() {
                                v.update(cx, |this, cx| this.open_folder(path, cx));
                            }
                        }),
                )
            }
            GameContextMenuEntry::OpenConfigFolder => {
                let v = view.clone();
                let path = config_dir.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Open config folder")
                        .icon(IconName::FolderOpen)
                        .on_click(move |_, cx| {
                            if let Some(path) = path.clone() {
                                v.update(cx, |this, cx| this.open_folder(path, cx));
                            }
                        }),
                )
            }
            GameContextMenuEntry::ChangeFolder { has_path, disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let (label, icon) = if has_path {
                    ("Change game folder…", IconName::Pencil)
                } else {
                    ("Choose game folder…", IconName::FolderOpen)
                };
                FlyoutItem::Action(
                    MenuEntry::new(label)
                        .icon(icon)
                        .disabled(disabled)
                        .on_click(move |window, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| this.pick_game_folder(gid, window, cx));
                        }),
                )
            }
            GameContextMenuEntry::CopyLoadout { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Copy loadout")
                        .icon(IconName::Share2)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            v.update(cx, |this, cx| this.copy_game_loadout(gid, cx));
                        }),
                )
            }
            GameContextMenuEntry::ImportLoadout { disabled } => {
                let v = view.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Import loadout…")
                        .icon(IconName::Import)
                        .disabled(disabled)
                        .on_click(move |window, cx| {
                            v.update(cx, |this, cx| this.open_import_loadout_dialog(window, cx));
                        }),
                )
            }
            GameContextMenuEntry::Vanilla { action, disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mut item = MenuEntry::new(action.context_menu_label())
                    .disabled(disabled)
                    .on_click(move |_, cx| {
                        let gid = gid.clone();
                        v.update(cx, |this, cx| match action {
                            VanillaAction::DisableAll => this.disable_all_mods(gid, cx),
                            VanillaAction::Restore(_) => this.restore_vanilla_snapshot(gid, cx),
                        });
                    });
                if matches!(action, VanillaAction::Restore(_)) {
                    item = item.icon(IconName::RotateCcw);
                }
                FlyoutItem::Action(item)
            }
        };
        items.push(item);
    }
    items
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateAllButtonState {
    Hidden,
    Idle { updates: usize, disabled: bool },
    Cancel,
    Cancelling,
}

pub(crate) fn update_all_button_state(
    updates: usize,
    updating_all: bool,
    cancelling: bool,
    game_locked: bool,
) -> UpdateAllButtonState {
    if updating_all {
        if cancelling {
            UpdateAllButtonState::Cancelling
        } else {
            UpdateAllButtonState::Cancel
        }
    } else if updates > 0 {
        UpdateAllButtonState::Idle {
            updates,
            disabled: game_locked,
        }
    } else {
        UpdateAllButtonState::Hidden
    }
}

pub fn render_game_header(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    counts: crate::state::GameCounts,
    content_width: f32,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (
        game_id,
        title,
        enabled_catalog_mods,
        snapshot_count,
        folder,
        game_busy,
        is_launching,
        game_locked,
        can_play,
        catalog_loading,
        updating_all,
        cancelling_update_all,
        catalog_error,
        catalog_source,
        offline_error,
    ) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let active_game = app.active_game();
        let game_id = active_game.map(|g| g.id.clone());
        let title = active_game
            .map(|g| g.name.clone())
            .unwrap_or_else(|| "Rainstaller".to_string());
        let enabled_catalog_mods = game_id
            .as_deref()
            .map(|id| app.enabled_catalog_mod_count(id))
            .unwrap_or(0);
        let snapshot_count = game_id
            .as_deref()
            .map(|id| app.vanilla_snapshot_count(id))
            .unwrap_or(0);
        let folder = game_id
            .as_deref()
            .map(|id| app.folder_info(id))
            .unwrap_or_default();
        let game_busy = game_id
            .as_deref()
            .is_some_and(|id| ops.has_active_game_op(id));
        let is_launching = game_id.as_deref().is_some_and(|id| ops.is_launching(id));
        let game_locked = game_id.as_deref().is_some_and(|id| ops.is_game_locked(id));
        let updating_all = game_id.as_deref().is_some_and(|id| ops.is_updating_all(id));
        let cancelling_update_all = game_id
            .as_deref()
            .is_some_and(|id| ops.is_cancelling_update_all(id));
        let can_play = game_id
            .as_deref()
            .is_some_and(|id| app.can_play_game(id, ops));
        (
            game_id,
            title,
            enabled_catalog_mods,
            snapshot_count,
            folder,
            game_busy,
            is_launching,
            game_locked,
            can_play,
            app.catalog_loading,
            updating_all,
            cancelling_update_all,
            app.catalog_error.clone(),
            app.catalog_source,
            app.offline_error.clone(),
        )
    };
    let active_path = folder.active_path().map(Path::to_path_buf);
    let is_verified = active_path.is_some() && folder.is_verified();
    let config_dir = is_verified.then(|| folder.config_dir.clone()).flatten();
    let has_banner = catalog_error.is_some()
        || (matches!(catalog_source, CatalogSource::Cache | CatalogSource::None)
            && offline_error.is_some())
        || (game_id.is_some() && !is_verified);

    let update_all_state = update_all_button_state(
        counts.updates,
        updating_all,
        cancelling_update_all,
        game_locked,
    );
    let show_update_all = !matches!(update_all_state, UpdateAllButtonState::Hidden);

    let med = motion::transition_med();
    let banner_t = transition(
        ("game-header-banner", "fade"),
        if has_banner { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let update_all_t = transition(
        ("game-header-update-all", "fade"),
        if show_update_all { 1.0_f32 } else { 0.0_f32 },
        med,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let p = theme::shell_palette(cx);
    let mono_family = cx.theme().mono_font_family.clone();

    let play_view = view.clone();
    let play_game_id = game_id.clone();
    let play_disabled = !can_play;
    let play_tone = play_button_tone(show_update_all);
    let play_tip = if is_launching {
        format!("Launching {title}…")
    } else if game_busy {
        "Wait for active mod operation to finish".to_string()
    } else if !is_verified {
        "Set a valid game folder to play".to_string()
    } else {
        format!("Launch {title} (F5)")
    };
    let vanilla_action = game_id.as_ref().and_then(|gid| {
        vanilla_button_action(counts.enabled, snapshot_count).map(|a| (gid.clone(), a))
    });
    let vanilla_disabled = game_locked;
    let vanilla_view = view.clone();
    let refresh_view = view.clone();
    let copy_loadout_view = view.clone();
    let import_loadout_view = view.clone();
    let update_all_view = view.clone();
    let update_all_game_id = game_id.clone();
    let (copy_loadout_disabled, _) =
        copy_loadout_button_state(enabled_catalog_mods, game_busy, is_launching);
    let (import_loadout_disabled, _) = import_loadout_button_state(game_busy, is_launching);
    let (loadout_trigger_disabled, loadout_trigger_tip) =
        loadout_menu_trigger_state(game_busy, is_launching);
    let compact = is_compact_header(content_width);
    let overflow_entries = overflow_menu_entries(
        game_id.is_some(),
        catalog_loading,
        config_dir.is_some(),
        copy_loadout_disabled,
        import_loadout_disabled,
        vanilla_action.as_ref().map(|(_, a)| *a),
        vanilla_disabled,
    );

    let header_row = h_flex()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(10.0))
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(6.0))
                .child(
                    h_flex().min_w_0().gap_3().items_center().child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::DISPLAY_FONT)
                            .text_size(px(26.0))
                            .font_weight(theme::LABEL_WEIGHT)
                            .text_color(p.ink)
                            .child(title),
                    ),
                )
                .when_some(game_id.clone(), |this, gid| {
                    let chip_view = view.clone();
                    let pick_view = view.clone();
                    let chip_gid = gid.clone();
                    let pick_gid = gid.clone();
                    let path_for_click = active_path.clone();
                    let has_path = active_path.is_some();
                    let chip_disabled = !has_path && game_locked;
                    let path_label = active_path
                        .as_deref()
                        .map(state::compact_path)
                        .unwrap_or_else(|| "Select game folder".to_string());
                    let chip_tip = path_for_click
                        .as_deref()
                        .map(|path| format!("Open folder: {}", path.display()))
                        .unwrap_or_else(|| "Select game folder".to_string());
                    let control_hover = p.control_hover;
                    let press = p.press;
                    let accent = p.accent;

                    this.child(
                        h_flex()
                            .min_w_0()
                            .gap(px(4.0))
                            .items_center()
                            .child(
                                BaseButton::new(SharedString::from(format!("folder-chip-{gid}")))
                                    .relative()
                                    .min_w_0()
                                    .h(px(28.0))
                                    .gap(px(7.0))
                                    .px(px(10.0))
                                    .flex()
                                    .items_center()
                                    .justify_start()
                                    .line_height(relative(4.0 / 3.0))
                                    .rounded(theme::RADIUS_CONTROL)
                                    .bg(p.control_face)
                                    .border_1()
                                    .border_color(p.stroke)
                                    .disabled(chip_disabled)
                                    .when(chip_disabled, |s| s.opacity(0.45))
                                    .when(!chip_disabled, |s| {
                                        s.cursor_pointer()
                                            .hover(move |s| s.bg(control_hover))
                                            .active(move |s| s.bg(press))
                                    })
                                    .focus_visible(move |s| s.shadow(controls::focus_ring(accent)))
                                    .accessibility_label(chip_tip.clone())
                                    .child(controls::control_edge(&p))
                                    .tooltip(move |window, cx| {
                                        controls::tooltip(chip_tip.clone(), window, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(move |_, window, cx| {
                                        if let Some(path) = path_for_click.clone() {
                                            chip_view.update(cx, |this, cx| {
                                                this.open_folder(path, cx);
                                            });
                                        } else {
                                            let gid = chip_gid.clone();
                                            chip_view.update(cx, |this, cx| {
                                                this.pick_game_folder(gid, window, cx);
                                            });
                                        }
                                    })
                                    .child(
                                        Icon::new(if is_verified {
                                            IconName::FolderCheck
                                        } else {
                                            IconName::TriangleAlert
                                        })
                                        .size(px(13.0))
                                        .text_color(
                                            if is_verified { p.success } else { p.warning },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_family.clone())
                                            .text_size(px(12.0))
                                            .text_color(if has_path { p.muted } else { p.ink })
                                            .child(path_label),
                                    )
                                    .when(has_path, |this| {
                                        let open_key =
                                            SharedString::from(format!("hdr-folder-open-{gid}"));
                                        this.child(div().flex_shrink_0().text_color(p.faint).child(
                                            motion::icon::MovingIcon::new(
                                                open_key.clone(),
                                                IconName::ExternalLink,
                                                px(12.0),
                                            ),
                                        ))
                                        .when(!chip_disabled, |this| {
                                            this.child(motion::icon::icon_probe(open_key))
                                        })
                                    }),
                            )
                            .child(
                                controls::button_small_motion(
                                    SharedString::from(format!("folder-pick-{gid}")),
                                    "",
                                    Some(if has_path {
                                        IconName::Pencil
                                    } else {
                                        IconName::FolderOpen
                                    }),
                                    SharedString::from(format!("hdr-folder-pick-{gid}")),
                                    Tone::Ghost,
                                    false,
                                    game_locked,
                                    &p,
                                )
                                .accessibility_label(if has_path {
                                    "Change game folder"
                                } else {
                                    "Choose game folder"
                                })
                                .tooltip(move |window, cx| {
                                    controls::tooltip(
                                        if has_path {
                                            "Change game folder"
                                        } else {
                                            "Choose game folder"
                                        },
                                        window,
                                        cx,
                                    )
                                })
                                .on_click(move |_, window, cx| {
                                    let gid = pick_gid.clone();
                                    pick_view.update(cx, |this, cx| {
                                        this.pick_game_folder(gid, window, cx);
                                    });
                                }),
                            )
                            .when_some(
                                (!compact).then(|| config_dir.clone()).flatten(),
                                |this, cfg_path| {
                                    let cfg_view = view.clone();
                                    let cfg_tip =
                                        format!("Open config folder: {}", cfg_path.display());
                                    this.child(
                                        controls::button_small_motion(
                                            SharedString::from(format!("config-folder-{gid}")),
                                            "",
                                            Some(IconName::FolderOpen),
                                            SharedString::from(format!("hdr-config-folder-{gid}")),
                                            Tone::Ghost,
                                            false,
                                            false,
                                            &p,
                                        )
                                        .accessibility_label("Open config folder")
                                        .tooltip(move |window, cx| {
                                            controls::tooltip(cfg_tip.clone(), window, cx)
                                        })
                                        .on_click(
                                            move |_, _, cx| {
                                                let path = cfg_path.clone();
                                                cfg_view.update(cx, |this, cx| {
                                                    this.open_folder(path, cx);
                                                });
                                            },
                                        ),
                                    )
                                },
                            ),
                    )
                }),
        )
        .child(
            h_flex()
                .gap(px(8.0))
                .items_center()
                .flex_shrink_0()
                .when(!compact, |this| {
                    let refresh_view = refresh_view.clone();
                    let copy_loadout_view = copy_loadout_view.clone();
                    let import_loadout_view = import_loadout_view.clone();
                    let vanilla_view = vanilla_view.clone();
                    let vanilla_action = vanilla_action.clone();
                    this.child(
                        controls::button_motion(
                            "refresh-catalog",
                            "Refresh",
                            Some(IconName::RefreshCw),
                            "hdr-refresh",
                            Tone::Plain,
                            catalog_loading,
                            false,
                            &p,
                        )
                        .tooltip(|window, cx| {
                            controls::tooltip("Refresh catalog (Ctrl+R)", window, cx)
                        })
                        .on_click(move |_, _, cx| {
                            refresh_view.update(cx, |this, cx| {
                                this.refresh_catalog(true, cx);
                            });
                        }),
                    )
                    .when_some(game_id.clone(), |this, gid| {
                        let copy_gid = gid.clone();
                        let copy_view = copy_loadout_view.clone();
                        let import_view = import_loadout_view.clone();
                        let trigger = controls::menu_trigger(
                            SharedString::from(format!("loadout-menu-trigger-{gid}")),
                            "Loadout",
                            None,
                            Some(IconName::ChevronDown),
                            Tone::Plain,
                            false,
                            loadout_trigger_disabled,
                            &p,
                        )
                        .tooltip(move |window, cx| {
                            controls::tooltip(loadout_trigger_tip, window, cx)
                        });
                        this.child(controls::menu_button(
                            "header-loadout-menu",
                            trigger,
                            loadout_trigger_disabled,
                            Anchor::TopRight,
                            move |_, _| {
                                let copy_gid = copy_gid.clone();
                                let copy_view = copy_view.clone();
                                let import_view = import_view.clone();
                                vec![
                                    FlyoutItem::Action(
                                        MenuEntry::new("Copy loadout")
                                            .icon(IconName::Share2)
                                            .disabled(copy_loadout_disabled)
                                            .on_click(move |_, cx| {
                                                let gid = copy_gid.clone();
                                                copy_view.update(cx, |this, cx| {
                                                    this.copy_game_loadout(gid, cx);
                                                });
                                            }),
                                    ),
                                    FlyoutItem::Action(
                                        MenuEntry::new("Import loadout")
                                            .icon(IconName::Import)
                                            .disabled(import_loadout_disabled)
                                            .on_click(move |window, cx| {
                                                import_view.update(cx, |this, cx| {
                                                    this.open_import_loadout_dialog(window, cx);
                                                });
                                            }),
                                    ),
                                ]
                            },
                        ))
                    })
                    .when_some(vanilla_action, |this, (gid, action)| {
                        let label = action.label();
                        let icon = match action {
                            VanillaAction::DisableAll => None,
                            VanillaAction::Restore(_) => Some(IconName::RotateCcw),
                        };
                        let tip = if is_launching {
                            "Wait for game launch to settle".to_string()
                        } else if game_busy {
                            "Wait for active mod operation to finish".to_string()
                        } else {
                            match action {
                                VanillaAction::DisableAll => {
                                    "Disable all enabled mods for a clean vanilla run".to_string()
                                }
                                VanillaAction::Restore(n) => {
                                    let noun = if n == 1 { "mod" } else { "mods" };
                                    format!("Re-enable {n} previously disabled {noun}")
                                }
                            }
                        };
                        let btn_id = match action {
                            VanillaAction::DisableAll => format!("vanilla-disable-all-{gid}"),
                            VanillaAction::Restore(_) => format!("vanilla-restore-{gid}"),
                        };
                        this.child(
                            controls::button_motion(
                                SharedString::from(btn_id),
                                label,
                                icon,
                                SharedString::from(format!("hdr-vanilla-{gid}")),
                                Tone::Plain,
                                false,
                                vanilla_disabled,
                                &p,
                            )
                            .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                            .on_click(move |_, _, cx| {
                                let gid = gid.clone();
                                vanilla_view.update(cx, |this, cx| match action {
                                    VanillaAction::DisableAll => this.disable_all_mods(gid, cx),
                                    VanillaAction::Restore(_) => {
                                        this.restore_vanilla_snapshot(gid, cx)
                                    }
                                });
                            }),
                        )
                    })
                })
                .when(compact, |this| {
                    let overflow_entries = overflow_entries.clone();
                    let overflow_gid = game_id.clone();
                    let overflow_cfg_dir = config_dir.clone();
                    let overflow_cfg_view = view.clone();
                    let refresh_view = refresh_view.clone();
                    let copy_loadout_view = copy_loadout_view.clone();
                    let import_loadout_view = import_loadout_view.clone();
                    let vanilla_view = vanilla_view.clone();
                    let trigger = controls::menu_trigger_motion(
                        "header-overflow-trigger",
                        "",
                        Some(IconName::Ellipsis),
                        None,
                        "hdr-overflow",
                        Tone::Plain,
                        false,
                        false,
                        &p,
                    )
                    .accessibility_label("More actions")
                    .tooltip(|window, cx| controls::tooltip("More actions", window, cx));
                    this.child(controls::menu_button(
                        "header-overflow-menu",
                        trigger,
                        false,
                        Anchor::TopRight,
                        move |_, _| {
                            let mut items = Vec::with_capacity(overflow_entries.len());
                            for entry in &overflow_entries {
                                let item = match *entry {
                                    OverflowMenuEntry::Refresh { disabled } => {
                                        let refresh_view = refresh_view.clone();
                                        FlyoutItem::Action(
                                            MenuEntry::new("Refresh")
                                                .icon(IconName::RefreshCw)
                                                .disabled(disabled)
                                                .on_click(move |_, cx| {
                                                    refresh_view.update(cx, |this, cx| {
                                                        this.refresh_catalog(true, cx);
                                                    });
                                                }),
                                        )
                                    }
                                    OverflowMenuEntry::Separator => FlyoutItem::Separator,
                                    OverflowMenuEntry::LaunchOptions => {
                                        let opts_gid = overflow_gid.clone();
                                        let opts_view = overflow_cfg_view.clone();
                                        FlyoutItem::Action(
                                            MenuEntry::new("Launch options…")
                                                .icon(IconName::Settings2)
                                                .on_click(move |window, cx| {
                                                    if let Some(gid) = opts_gid.clone() {
                                                        opts_view.update(cx, |this, cx| {
                                                            this.open_launch_options_dialog(
                                                                gid, false, window, cx,
                                                            );
                                                        });
                                                    }
                                                }),
                                        )
                                    }
                                    OverflowMenuEntry::OpenConfigFolder => {
                                        let path = overflow_cfg_dir.clone();
                                        let cfg_view = overflow_cfg_view.clone();
                                        FlyoutItem::Action(
                                            MenuEntry::new("Open config folder")
                                                .icon(IconName::FolderOpen)
                                                .on_click(move |_, cx| {
                                                    if let Some(path) = path.clone() {
                                                        cfg_view.update(cx, |this, cx| {
                                                            this.open_folder(path, cx);
                                                        });
                                                    }
                                                }),
                                        )
                                    }
                                    OverflowMenuEntry::CopyLoadout { disabled } => {
                                        let copy_gid = overflow_gid.clone();
                                        let copy_view = copy_loadout_view.clone();
                                        FlyoutItem::Action(
                                            MenuEntry::new("Copy loadout")
                                                .icon(IconName::Share2)
                                                .disabled(disabled)
                                                .on_click(move |_, cx| {
                                                    if let Some(gid) = copy_gid.clone() {
                                                        copy_view.update(cx, |this, cx| {
                                                            this.copy_game_loadout(gid, cx);
                                                        });
                                                    }
                                                }),
                                        )
                                    }
                                    OverflowMenuEntry::ImportLoadout { disabled } => {
                                        let import_view = import_loadout_view.clone();
                                        FlyoutItem::Action(
                                            MenuEntry::new("Import loadout")
                                                .icon(IconName::Import)
                                                .disabled(disabled)
                                                .on_click(move |window, cx| {
                                                    import_view.update(cx, |this, cx| {
                                                        this.open_import_loadout_dialog(window, cx);
                                                    });
                                                }),
                                        )
                                    }
                                    OverflowMenuEntry::Vanilla { action, disabled } => {
                                        let vanilla_gid = overflow_gid.clone();
                                        let vanilla_view = vanilla_view.clone();
                                        let mut item = MenuEntry::new(action.label())
                                            .disabled(disabled)
                                            .on_click(move |_, cx| {
                                                if let Some(gid) = vanilla_gid.clone() {
                                                    vanilla_view.update(
                                                        cx,
                                                        |this, cx| match action {
                                                            VanillaAction::DisableAll => {
                                                                this.disable_all_mods(gid, cx)
                                                            }
                                                            VanillaAction::Restore(_) => this
                                                                .restore_vanilla_snapshot(gid, cx),
                                                        },
                                                    );
                                                }
                                            });
                                        if matches!(action, VanillaAction::Restore(_)) {
                                            item = item.icon(IconName::RotateCcw);
                                        }
                                        FlyoutItem::Action(item)
                                    }
                                };
                                items.push(item);
                            }
                            items
                        },
                    ))
                })
                .when_some(play_game_id, |this, gid| {
                    let play_ctx_gid = gid.clone();
                    let play_ctx_view = play_view.clone();
                    this.child(
                        controls::button_motion(
                            SharedString::from(format!("game-play-{gid}")),
                            "Play",
                            Some(IconName::Play),
                            SharedString::from(format!("hdr-play-{gid}")),
                            play_tone,
                            is_launching,
                            play_disabled,
                            &p,
                        )
                        .tooltip(move |window, cx| controls::tooltip(play_tip.clone(), window, cx))
                        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                            cx.stop_propagation();
                            let items = build_play_context_menu(
                                play_ctx_view.clone(),
                                play_ctx_gid.clone(),
                                cx,
                            );
                            play_ctx_view.update(cx, |this, cx| {
                                this.open_context_menu(event.position, items, window, cx);
                            });
                        })
                        .on_click(move |_, _, cx| {
                            let gid = gid.clone();
                            play_view.update(cx, |this, cx| {
                                this.launch_game(gid, cx);
                            });
                        }),
                    )
                })
                .when(show_update_all, |this| {
                    let update_gid = update_all_game_id.clone();
                    let update_motion_key = SharedString::from(format!(
                        "hdr-update-all-{}",
                        update_all_game_id.as_deref().unwrap_or("active")
                    ));
                    let btn = match update_all_state {
                        UpdateAllButtonState::Idle { updates, disabled } => {
                            controls::button_motion(
                                "update-all",
                                format!("Update All ({updates})"),
                                Some(IconName::ArrowDownToLine),
                                update_motion_key,
                                Tone::Accent,
                                false,
                                disabled,
                                &p,
                            )
                            .on_click(move |_, _, cx| {
                                if let Some(gid) = update_gid.clone() {
                                    update_all_view.update(cx, |this, cx| {
                                        this.update_all(gid, cx);
                                    });
                                }
                            })
                        }
                        UpdateAllButtonState::Cancel => controls::button_motion(
                            "update-all",
                            "Cancel",
                            Some(IconName::Close),
                            update_motion_key,
                            Tone::Plain,
                            false,
                            false,
                            &p,
                        )
                        .tooltip(|window, cx| {
                            controls::tooltip("Cancel remaining updates", window, cx)
                        })
                        .on_click(move |_, _, cx| {
                            if let Some(gid) = update_gid.clone() {
                                update_all_view.update(cx, |this, cx| {
                                    this.cancel_update_all(gid, cx);
                                });
                            }
                        }),
                        UpdateAllButtonState::Cancelling => controls::button(
                            "update-all",
                            "Cancelling…",
                            None,
                            Tone::Plain,
                            true,
                            true,
                            &p,
                        ),
                        UpdateAllButtonState::Hidden => unreachable!(),
                    };
                    this.child(div().opacity(update_all_t).child(btn))
                }),
        );

    let status_banner = if let Some(err) = catalog_error {
        let retry_view = view.clone();
        let text = format!("Catalog error: {err}");
        let tip = text.clone();
        Some(
            h_flex()
                .mx(px(16.0))
                .mb(px(10.0))
                .px(px(14.0))
                .py(px(9.0))
                .gap_3()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_CARD)
                .bg(p.banner_danger_bg)
                .border_1()
                .border_color(p.banner_danger_border)
                .opacity(banner_t)
                .child(
                    h_flex()
                        .id("header-cat-err-text")
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(14.0))
                                .text_color(p.banner_danger_fg),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.0))
                                .text_color(p.banner_danger_fg)
                                .child(text),
                        ),
                )
                .child(
                    controls::button_small(
                        "retry-catalog-error",
                        "Retry",
                        None,
                        Tone::Plain,
                        false,
                        false,
                        &p,
                    )
                    .on_click(move |_, _, cx| {
                        retry_view.update(cx, |this, cx| {
                            this.refresh_catalog(true, cx);
                        });
                    }),
                ),
        )
    } else if matches!(catalog_source, CatalogSource::Cache | CatalogSource::None)
        && let Some(err) = offline_error
    {
        let notice = if catalog_source == CatalogSource::Cache {
            format!("Offline — showing saved catalog: {err}")
        } else {
            format!("Offline — no saved catalog available: {err}")
        };
        let tip = notice.clone();
        let retry_view = view.clone();
        Some(
            h_flex()
                .mx(px(16.0))
                .mb(px(10.0))
                .px(px(14.0))
                .py(px(9.0))
                .gap_3()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_CARD)
                .bg(p.banner_warning_bg)
                .border_1()
                .border_color(p.banner_warning_border)
                .opacity(banner_t)
                .child(
                    h_flex()
                        .id("header-offline-text")
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
                        .child(
                            Icon::new(IconName::WifiOff)
                                .size(px(14.0))
                                .text_color(p.banner_warning_fg),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.0))
                                .text_color(p.banner_warning_fg)
                                .child(notice),
                        ),
                )
                .child(
                    controls::button_small(
                        "retry-catalog-offline",
                        "Retry",
                        None,
                        Tone::Plain,
                        false,
                        false,
                        &p,
                    )
                    .on_click(move |_, _, cx| {
                        retry_view.update(cx, |this, cx| {
                            this.refresh_catalog(true, cx);
                        });
                    }),
                ),
        )
    } else if let Some(gid) = game_id
        && !is_verified
    {
        let pick_view = view;
        Some(
            h_flex()
                .mx(px(16.0))
                .mb(px(10.0))
                .px(px(14.0))
                .py(px(9.0))
                .gap_3()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_CARD)
                .bg(p.banner_warning_bg)
                .border_1()
                .border_color(p.banner_warning_border)
                .opacity(banner_t)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(14.0))
                                .text_color(p.banner_warning_fg),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.0))
                                .text_color(p.banner_warning_fg)
                                .child(
                                    "Game folder not verified — choose your installation folder before installing mods.",
                                ),
                        ),
                )
                .child(
                    controls::button_small(
                        SharedString::from(format!("strip-pick-folder-{gid}")),
                        "Choose folder…",
                        None,
                        Tone::Plain,
                        false,
                        game_locked,
                        &p,
                    )
                    .on_click(move |_, window, cx| {
                        let gid = gid.clone();
                        pick_view.update(cx, |this, cx| {
                            this.pick_game_folder(gid, window, cx);
                        });
                    }),
                ),
        )
    } else {
        None
    };

    v_flex()
        .w_full()
        .flex_shrink_0()
        .child(header_row)
        .when_some(status_banner, |this, banner| this.child(banner))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_button_action_selects_disable_restore_or_hidden() {
        let disable = vanilla_button_action(3, 0);
        assert_eq!(disable, Some(VanillaAction::DisableAll));
        assert_eq!(disable.unwrap().label(), "Disable all");

        // Enabled mods take precedence even if a stale snapshot count were present.
        assert_eq!(vanilla_button_action(1, 2), Some(VanillaAction::DisableAll));

        let restore = vanilla_button_action(0, 4);
        assert_eq!(restore, Some(VanillaAction::Restore(4)));
        assert_eq!(restore.unwrap().label(), "Restore (4)");

        assert_eq!(vanilla_button_action(0, 0), None);
    }

    #[test]
    fn play_button_tone_promotes_accent_unless_update_all_visible() {
        assert_eq!(play_button_tone(false), Tone::Accent);
        assert_eq!(play_button_tone(true), Tone::Plain);
    }

    #[test]
    fn copy_and_import_loadout_button_states_handle_busy_launching_and_empty() {
        assert_eq!(
            copy_loadout_button_state(2, false, false),
            (false, "Copy loadout code")
        );
        assert_eq!(
            copy_loadout_button_state(0, false, false),
            (true, "Enable at least one catalog mod to copy a loadout")
        );
        assert_eq!(
            copy_loadout_button_state(2, true, false),
            (true, "Wait for active mod operation to finish")
        );
        assert_eq!(
            copy_loadout_button_state(0, true, true),
            (true, "Wait for game launch to settle")
        );

        assert_eq!(
            import_loadout_button_state(false, false),
            (false, "Import loadout code")
        );
        assert_eq!(
            import_loadout_button_state(true, false),
            (true, "Wait for active mod operation to finish")
        );
        assert_eq!(
            import_loadout_button_state(false, true),
            (true, "Wait for game launch to settle")
        );
    }

    #[test]
    fn update_all_button_state_keeps_cancel_visible_when_updates_drop_to_zero() {
        assert_eq!(
            update_all_button_state(0, false, false, false),
            UpdateAllButtonState::Hidden
        );
        assert_eq!(
            update_all_button_state(3, false, false, false),
            UpdateAllButtonState::Idle {
                updates: 3,
                disabled: false,
            }
        );
        assert_eq!(
            update_all_button_state(3, false, false, true),
            UpdateAllButtonState::Idle {
                updates: 3,
                disabled: true,
            }
        );
        // Active batch keeps Cancel visible & clickable even after counts.updates hits 0.
        assert_eq!(
            update_all_button_state(0, true, false, true),
            UpdateAllButtonState::Cancel
        );
        assert_eq!(
            update_all_button_state(0, true, true, true),
            UpdateAllButtonState::Cancelling
        );
    }

    #[test]
    fn header_compact_breakpoint_uses_840px_and_ignores_non_positive_widths() {
        assert!(!is_compact_header(0.0));
        assert!(!is_compact_header(-10.0));
        assert!(!is_compact_header(f32::NAN));
        assert!(is_compact_header(839.5));
        assert!(!is_compact_header(840.0));
        assert!(!is_compact_header(976.0));
    }

    #[test]
    fn loadout_menu_trigger_disables_only_when_busy_or_launching() {
        assert_eq!(
            loadout_menu_trigger_state(false, false),
            (false, "Copy or import a co-op loadout")
        );
        assert_eq!(
            loadout_menu_trigger_state(true, false),
            (true, "Wait for active mod operation to finish")
        );
        assert_eq!(
            loadout_menu_trigger_state(false, true),
            (true, "Wait for game launch to settle")
        );
        assert_eq!(
            loadout_menu_trigger_state(true, true),
            (true, "Wait for game launch to settle")
        );
    }

    #[test]
    fn overflow_menu_entries_preserve_order_separators_and_gating() {
        let full = overflow_menu_entries(
            true,
            false,
            false,
            false,
            false,
            Some(VanillaAction::DisableAll),
            false,
        );
        assert_eq!(
            full,
            vec![
                OverflowMenuEntry::Refresh { disabled: false },
                OverflowMenuEntry::Separator,
                OverflowMenuEntry::LaunchOptions,
                OverflowMenuEntry::CopyLoadout { disabled: false },
                OverflowMenuEntry::ImportLoadout { disabled: false },
                OverflowMenuEntry::Separator,
                OverflowMenuEntry::Vanilla {
                    action: VanillaAction::DisableAll,
                    disabled: false,
                },
            ]
        );

        let no_vanilla = overflow_menu_entries(true, true, false, true, true, None, true);
        assert_eq!(
            no_vanilla,
            vec![
                OverflowMenuEntry::Refresh { disabled: true },
                OverflowMenuEntry::Separator,
                OverflowMenuEntry::LaunchOptions,
                OverflowMenuEntry::CopyLoadout { disabled: true },
                OverflowMenuEntry::ImportLoadout { disabled: true },
            ]
        );

        let restore = overflow_menu_entries(
            true,
            false,
            false,
            true,
            false,
            Some(VanillaAction::Restore(4)),
            true,
        );
        assert_eq!(
            restore.last(),
            Some(&OverflowMenuEntry::Vanilla {
                action: VanillaAction::Restore(4),
                disabled: true,
            })
        );

        assert_eq!(
            overflow_menu_entries(false, false, false, true, true, None, false),
            vec![OverflowMenuEntry::Refresh { disabled: false }]
        );
    }

    #[test]
    fn game_context_menu_entries_matches_play_update_folder_loadout_and_vanilla_gating() {
        let full = game_context_menu_entries(&GameContextMenuInput {
            can_play: true,
            updates: 2,
            updating_all: false,
            cancelling_update_all: false,
            has_folder_path: true,
            folder_verified: true,
            has_config_dir: false,
            game_busy: false,
            is_launching: false,
            game_locked: false,
            enabled_catalog_mods: 1,
            vanilla_action: Some(VanillaAction::DisableAll),
        });
        assert_eq!(
            full,
            vec![
                GameContextMenuEntry::Play { disabled: false },
                GameContextMenuEntry::LaunchOptions,
                GameContextMenuEntry::UpdateAll {
                    count: 2,
                    disabled: false,
                },
                GameContextMenuEntry::Separator,
                GameContextMenuEntry::OpenFolder { disabled: false },
                GameContextMenuEntry::ChangeFolder {
                    has_path: true,
                    disabled: false,
                },
                GameContextMenuEntry::Separator,
                GameContextMenuEntry::CopyLoadout { disabled: false },
                GameContextMenuEntry::ImportLoadout { disabled: false },
                GameContextMenuEntry::Vanilla {
                    action: VanillaAction::DisableAll,
                    disabled: false,
                },
            ]
        );

        let updating = game_context_menu_entries(&GameContextMenuInput {
            can_play: false,
            updates: 2,
            updating_all: true,
            cancelling_update_all: false,
            has_folder_path: true,
            folder_verified: true,
            has_config_dir: false,
            game_busy: true,
            is_launching: false,
            game_locked: true,
            enabled_catalog_mods: 1,
            vanilla_action: Some(VanillaAction::DisableAll),
        });
        assert_eq!(
            updating,
            vec![
                GameContextMenuEntry::Play { disabled: true },
                GameContextMenuEntry::LaunchOptions,
                GameContextMenuEntry::CancelUpdate { disabled: false },
                GameContextMenuEntry::Separator,
                GameContextMenuEntry::OpenFolder { disabled: false },
                GameContextMenuEntry::ChangeFolder {
                    has_path: true,
                    disabled: true,
                },
                GameContextMenuEntry::Separator,
                GameContextMenuEntry::CopyLoadout { disabled: true },
                GameContextMenuEntry::ImportLoadout { disabled: true },
                GameContextMenuEntry::Vanilla {
                    action: VanillaAction::DisableAll,
                    disabled: true,
                },
            ]
        );

        let cancelling = game_context_menu_entries(&GameContextMenuInput {
            can_play: false,
            updates: 0,
            updating_all: true,
            cancelling_update_all: true,
            has_folder_path: true,
            folder_verified: true,
            has_config_dir: false,
            game_busy: true,
            is_launching: false,
            game_locked: true,
            enabled_catalog_mods: 0,
            vanilla_action: None,
        });
        assert!(cancelling.contains(&GameContextMenuEntry::CancelUpdate { disabled: true }));

        let unverified = game_context_menu_entries(&GameContextMenuInput {
            can_play: false,
            updates: 0,
            updating_all: false,
            cancelling_update_all: false,
            has_folder_path: false,
            folder_verified: false,
            has_config_dir: false,
            game_busy: false,
            is_launching: false,
            game_locked: false,
            enabled_catalog_mods: 0,
            vanilla_action: None,
        });
        assert_eq!(
            unverified,
            vec![
                GameContextMenuEntry::Play { disabled: true },
                GameContextMenuEntry::LaunchOptions,
                GameContextMenuEntry::Separator,
                GameContextMenuEntry::OpenFolder { disabled: true },
                GameContextMenuEntry::ChangeFolder {
                    has_path: false,
                    disabled: false,
                },
                GameContextMenuEntry::Separator,
                GameContextMenuEntry::CopyLoadout { disabled: true },
                GameContextMenuEntry::ImportLoadout { disabled: false },
            ]
        );

        let restore = game_context_menu_entries(&GameContextMenuInput {
            can_play: true,
            updates: 0,
            updating_all: false,
            cancelling_update_all: false,
            has_folder_path: true,
            folder_verified: true,
            has_config_dir: false,
            game_busy: false,
            is_launching: false,
            game_locked: false,
            enabled_catalog_mods: 0,
            vanilla_action: Some(VanillaAction::Restore(3)),
        });
        assert_eq!(
            restore.last(),
            Some(&GameContextMenuEntry::Vanilla {
                action: VanillaAction::Restore(3),
                disabled: false,
            })
        );
    }

    #[test]
    fn config_folder_entry_appears_in_context_and_overflow_menus_only_when_present() {
        let with_cfg = game_context_menu_entries(&GameContextMenuInput {
            can_play: true,
            updates: 0,
            updating_all: false,
            cancelling_update_all: false,
            has_folder_path: true,
            folder_verified: true,
            has_config_dir: true,
            game_busy: false,
            is_launching: false,
            game_locked: false,
            enabled_catalog_mods: 1,
            vanilla_action: None,
        });
        let open_pos = with_cfg
            .iter()
            .position(|e| matches!(e, GameContextMenuEntry::OpenFolder { .. }))
            .expect("OpenFolder present");
        assert_eq!(
            with_cfg.get(open_pos + 1),
            Some(&GameContextMenuEntry::OpenConfigFolder)
        );

        let without_cfg = game_context_menu_entries(&GameContextMenuInput {
            can_play: true,
            updates: 0,
            updating_all: false,
            cancelling_update_all: false,
            has_folder_path: true,
            folder_verified: true,
            has_config_dir: false,
            game_busy: false,
            is_launching: false,
            game_locked: false,
            enabled_catalog_mods: 1,
            vanilla_action: None,
        });
        assert!(!without_cfg.contains(&GameContextMenuEntry::OpenConfigFolder));

        let overflow_with = overflow_menu_entries(true, false, true, false, false, None, false);
        assert!(overflow_with.contains(&OverflowMenuEntry::OpenConfigFolder));
        let overflow_without = overflow_menu_entries(true, false, false, false, false, None, false);
        assert!(!overflow_without.contains(&OverflowMenuEntry::OpenConfigFolder));
    }

    #[test]
    fn play_context_menu_entries_include_steam_only_when_app_id_present() {
        let steam_game = play_context_menu_entries(LaunchMode::Steam, true);
        assert_eq!(
            steam_game,
            vec![
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Auto,
                    checked: false,
                },
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Steam,
                    checked: true,
                },
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Direct,
                    checked: false,
                },
                PlayMenuEntry::Separator,
                PlayMenuEntry::LaunchOptions,
            ]
        );

        let non_steam_game = play_context_menu_entries(LaunchMode::Direct, false);
        assert_eq!(
            non_steam_game,
            vec![
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Auto,
                    checked: false,
                },
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Direct,
                    checked: true,
                },
                PlayMenuEntry::Separator,
                PlayMenuEntry::LaunchOptions,
            ]
        );

        // If a non-Steam game somehow had LaunchMode::Steam saved, Direct is shown as checked.
        let non_steam_fallback = play_context_menu_entries(LaunchMode::Steam, false);
        assert_eq!(
            non_steam_fallback,
            vec![
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Auto,
                    checked: false,
                },
                PlayMenuEntry::Mode {
                    mode: LaunchMode::Direct,
                    checked: true,
                },
                PlayMenuEntry::Separator,
                PlayMenuEntry::LaunchOptions,
            ]
        );
    }
}
