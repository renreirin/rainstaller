use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Bounds, Entity, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window,
    assets::IconName,
    base::motion::transition,
    component::{
        ActiveTheme as _, Icon, Sizable as _, Size, h_flex, progress::Progress,
        scroll::ScrollableElement as _, skeleton::Skeleton, v_flex,
    },
    div, point,
    prelude::FluentBuilder as _,
    px, uniform_list,
};
use rainstaller_core::{APP_VERSION, ModStatus};

use crate::{
    controls::{self, Tone},
    menus::{FlyoutItem, MenuEntry},
    motion,
    state::{self, AppModel, MergedModItem, ModFilter, ModOpState, OpsModel},
    theme,
    window::RainstallerWindow,
};

/// Compact Fluent 2 list row height.
pub const MOD_ROW_HEIGHT: Pixels = px(74.0);
const SKELETON_ROW_COUNT: usize = 6;

struct RowSnapshot<'a> {
    item: &'a MergedModItem,
    op: Option<ModOpState>,
    game_locked: bool,
    game_launching: bool,
    conflict_names: Vec<String>,
    selected: bool,
    keyboard_focused: bool,
    is_last: bool,
}

pub(crate) fn pill(label: impl Into<SharedString>, bg: Hsla, fg: Hsla) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(theme::RADIUS_CONTROL)
        .bg(bg)
        .text_size(px(11.0))
        .font_weight(theme::LABEL_WEIGHT)
        .text_color(fg)
        .child(label.into())
}

pub(crate) fn pill_with_tooltip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    tip: String,
) -> impl IntoElement {
    div()
        .id(id.into())
        .tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
        .child(pill(label, bg, fg))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModPillKind {
    Drifted,
    MissingPayload,
    Unlisted,
    Unsupported,
    RequiresAppUpdate,
    Conflicts,
}

pub(crate) fn mod_pill_tooltip(
    kind: ModPillKind,
    item: &MergedModItem,
    conflict_names: &[String],
) -> String {
    match kind {
        ModPillKind::Drifted => {
            "Deployed files on disk differ from the tracked install. Repair or reinstall to reconcile."
                .to_string()
        }
        ModPillKind::MissingPayload => {
            "Saved files for this disabled mod are missing from .rainstaller/disabled/. Repair or uninstall to resolve."
                .to_string()
        }
        ModPillKind::Unlisted => {
            "No longer listed in the current catalog. Installed locally; you can still toggle or uninstall it."
                .to_string()
        }
        ModPillKind::Unsupported => {
            "This mod's install method is not supported by this version of Rainstaller.".to_string()
        }
        ModPillKind::RequiresAppUpdate => match item
            .min_app_version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            Some(min) => format!(
                "Requires Rainstaller v{} or newer (current: v{}).",
                state::normalize_version_tag(min),
                state::normalize_version_tag(APP_VERSION)
            ),
            None => "Requires a newer version of Rainstaller.".to_string(),
        },
        ModPillKind::Conflicts => {
            let names = if conflict_names.is_empty() {
                item.active_conflicts.join(", ")
            } else {
                conflict_names.join(", ")
            };
            if conflict_names.len().max(item.active_conflicts.len()) == 1 {
                format!("Conflicts with enabled mod: {names}. Disable it first.")
            } else {
                format!("Conflicts with enabled mods: {names}. Disable them first.")
            }
        }
    }
}

pub(crate) fn disabled_action_tooltip(
    mod_busy: bool,
    game_launching: bool,
    game_locked: bool,
    item: &MergedModItem,
    conflict_names: &[String],
    check_blocked: bool,
) -> Option<String> {
    if game_launching {
        return Some("Wait for game launch to settle".to_string());
    }
    if mod_busy {
        return Some("Wait for current mod operation to finish".to_string());
    }
    if game_locked {
        return Some("Wait for active mod operation to finish".to_string());
    }
    if !check_blocked {
        return None;
    }
    if item.requires_app_update {
        return Some(
            match item
                .min_app_version
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                Some(min) => format!(
                    "Requires Rainstaller v{} or newer",
                    state::normalize_version_tag(min)
                ),
                None => "Requires a newer version of Rainstaller".to_string(),
            },
        );
    }
    if item.unsupported_strategy {
        return Some("Install method is not supported by this version of Rainstaller".to_string());
    }
    if !item.active_conflicts.is_empty() {
        let names = if conflict_names.is_empty() {
            item.active_conflicts.join(", ")
        } else {
            conflict_names.join(", ")
        };
        let count = conflict_names.len().max(item.active_conflicts.len());
        return Some(if count == 1 {
            format!("Conflicts with {names} — disable it first")
        } else {
            format!("Conflicts with {names} — disable conflicting mods first")
        });
    }
    None
}

pub(crate) fn mono_pill(
    label: impl Into<SharedString>,
    bg: Hsla,
    fg: Hsla,
    cx: &App,
) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(theme::RADIUS_CONTROL)
        .bg(bg)
        .font_family(cx.theme().mono_font_family.clone())
        .font_features(theme::tabular())
        .text_size(px(11.0))
        .font_weight(theme::LABEL_WEIGHT)
        .text_color(fg)
        .child(label.into())
}

pub(crate) fn role_label(role: Option<&str>) -> Option<&'static str> {
    let role = role?.trim();
    if role.eq_ignore_ascii_case("framework") {
        Some("Framework")
    } else if role.eq_ignore_ascii_case("library") {
        Some("Library")
    } else {
        None
    }
}

pub(crate) fn role_icon(role: Option<&str>) -> IconName {
    let Some(role) = role.map(str::trim) else {
        return IconName::Puzzle;
    };
    if role.eq_ignore_ascii_case("framework") {
        IconName::Blocks
    } else if role.eq_ignore_ascii_case("library") {
        IconName::Boxes
    } else {
        IconName::Puzzle
    }
}

pub(crate) fn op_readout(op: &ModOpState) -> String {
    if let Some(progress) = op.progress.as_ref() {
        let pct = op.percent.round().clamp(0.0, 100.0) as u32;
        let speed = state::format_speed(progress.speed_bytes_per_sec);
        let eta = state::format_eta(progress.eta_seconds);
        if speed.is_empty() && eta.is_empty() {
            format!("{pct}%")
        } else if eta.is_empty() {
            format!("{pct}% · {speed}")
        } else {
            format!("{pct}% · {speed} · {eta}")
        }
    } else if !op.message.trim().is_empty() {
        op.message.clone()
    } else {
        state::format_stage(&op.stage)
    }
}

pub(crate) fn is_blocked(item: &MergedModItem) -> bool {
    item.unsupported_strategy || item.requires_app_update || !item.active_conflicts.is_empty()
}

pub(crate) fn row_controls_disabled(
    mod_busy: bool,
    game_locked: bool,
    blocked: bool,
    enabled: bool,
) -> (bool, bool) {
    let action_disabled = mod_busy || game_locked;
    (action_disabled, action_disabled || (blocked && !enabled))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModContextMenuInput {
    pub installed: bool,
    pub enabled: bool,
    pub has_update: bool,
    pub blocked: bool,
    pub mod_busy: bool,
    pub mod_downloading: bool,
    pub game_locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModContextMenuEntry {
    CancelDownload,
    Install { disabled: bool },
    Enable { disabled: bool },
    Disable { disabled: bool },
    Update { disabled: bool },
    Inspect,
    Separator,
    Verify { disabled: bool },
    Repair { disabled: bool },
    Uninstall { disabled: bool },
}

pub(crate) fn mod_context_menu_entries(input: &ModContextMenuInput) -> Vec<ModContextMenuEntry> {
    let downloading = input.mod_busy && input.mod_downloading;
    let action_disabled = input.mod_busy || input.game_locked;

    if !input.installed {
        let primary = if downloading {
            ModContextMenuEntry::CancelDownload
        } else {
            ModContextMenuEntry::Install {
                disabled: action_disabled || input.blocked,
            }
        };
        return vec![primary, ModContextMenuEntry::Inspect];
    }

    let mut entries = Vec::with_capacity(8);
    if downloading {
        entries.push(ModContextMenuEntry::CancelDownload);
    } else {
        if input.enabled {
            entries.push(ModContextMenuEntry::Disable {
                disabled: action_disabled,
            });
        } else {
            entries.push(ModContextMenuEntry::Enable {
                disabled: action_disabled || input.blocked,
            });
        }
        if input.has_update {
            entries.push(ModContextMenuEntry::Update {
                disabled: action_disabled || input.blocked,
            });
        }
    }
    entries.push(ModContextMenuEntry::Inspect);
    entries.push(ModContextMenuEntry::Separator);
    entries.push(ModContextMenuEntry::Verify {
        disabled: action_disabled,
    });
    entries.push(ModContextMenuEntry::Repair {
        disabled: action_disabled,
    });
    entries.push(ModContextMenuEntry::Separator);
    entries.push(ModContextMenuEntry::Uninstall {
        disabled: action_disabled,
    });
    entries
}

pub(crate) fn build_mod_context_menu(
    view: Entity<RainstallerWindow>,
    game_id: String,
    mod_id: String,
    cx: &App,
) -> Vec<FlyoutItem> {
    let input = {
        let win = view.read(cx);
        let app = win.app.read(cx);
        let ops = win.ops.read(cx);
        let merged = app.merged_mods(&game_id);
        let Some(item) = merged.iter().find(|m| m.id == mod_id) else {
            return Vec::new();
        };
        let op = ops.op_for_game(&game_id, &mod_id);
        ModContextMenuInput {
            installed: item.installed.is_some(),
            enabled: item.enabled,
            has_update: item.has_update,
            blocked: is_blocked(item),
            mod_busy: op.is_some(),
            mod_downloading: op.is_some_and(|op| {
                op.progress.is_some() || op.stage.eq_ignore_ascii_case("downloading")
            }),
            game_locked: ops.is_game_locked(&game_id),
        }
    };

    let mut items = Vec::new();
    for entry in mod_context_menu_entries(&input) {
        let item = match entry {
            ModContextMenuEntry::CancelDownload => {
                let v = view.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Cancel download")
                        .icon(IconName::Close)
                        .on_click(move |_, cx| {
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.cancel_mod_op(mid, cx));
                        }),
                )
            }
            ModContextMenuEntry::Install { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Install")
                        .icon(IconName::Download)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.install_mod(gid, mid, cx));
                        }),
                )
            }
            ModContextMenuEntry::Enable { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Enable")
                        .icon(IconName::CircleCheck)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.toggle_mod(gid, mid, true, false, cx));
                        }),
                )
            }
            ModContextMenuEntry::Disable { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Disable")
                        .icon(IconName::Minus)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.toggle_mod(gid, mid, false, false, cx));
                        }),
                )
            }
            ModContextMenuEntry::Update { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Update")
                        .icon(IconName::ArrowDownToLine)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.update_mod(gid, mid, cx));
                        }),
                )
            }
            ModContextMenuEntry::Inspect => {
                let v = view.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(MenuEntry::new("Inspect").icon(IconName::Info).on_click(
                    move |_, cx| {
                        let mid = mid.clone();
                        v.update(cx, |this, cx| this.select_mod(mid, cx));
                    },
                ))
            }
            ModContextMenuEntry::Separator => FlyoutItem::Separator,
            ModContextMenuEntry::Verify { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Verify integrity")
                        .icon(IconName::ShieldCheck)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.verify_mod(gid, mid, cx));
                        }),
                )
            }
            ModContextMenuEntry::Repair { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Repair")
                        .icon(IconName::Wrench)
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.repair_mod(gid, mid, cx));
                        }),
                )
            }
            ModContextMenuEntry::Uninstall { disabled } => {
                let v = view.clone();
                let gid = game_id.clone();
                let mid = mod_id.clone();
                FlyoutItem::Action(
                    MenuEntry::new("Uninstall…")
                        .icon(IconName::Trash)
                        .danger()
                        .disabled(disabled)
                        .on_click(move |_, cx| {
                            let gid = gid.clone();
                            let mid = mid.clone();
                            v.update(cx, |this, cx| this.request_uninstall_mod(gid, mid, cx));
                        }),
                )
            }
        };
        items.push(item);
    }
    items
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_contextual_action(
    view: Entity<RainstallerWindow>,
    item: &MergedModItem,
    is_busy: bool,
    is_downloading: bool,
    game_locked: bool,
    game_launching: bool,
    conflict_names: &[String],
    id_prefix: &str,
    primary_cta: bool,
    p: &theme::ShellPalette,
) -> Option<AnyElement> {
    let game_id = item.game_id.clone();
    let mod_id = item.id.clone();

    if is_busy && is_downloading {
        let cancel_view = view;
        return Some(
            controls::button_small(
                SharedString::from(format!("{id_prefix}-cancel-{mod_id}")),
                "Cancel",
                None,
                Tone::Ghost,
                false,
                false,
                p,
            )
            .on_click(move |_, _, cx| {
                let mod_id = mod_id.clone();
                cancel_view.update(cx, |this, cx| {
                    this.cancel_mod_op(mod_id, cx);
                });
            })
            .into_any_element(),
        );
    }

    let action_disabled = is_busy || game_locked;
    let make = |id: String, label: &'static str, tone: Tone, disabled: bool| {
        if primary_cta {
            controls::button(id, label, None, tone, false, disabled, p)
        } else {
            controls::button_small(id, label, None, tone, false, disabled, p)
        }
    };

    if item.installed.is_none() {
        let install_view = view;
        let tone = if primary_cta {
            Tone::Accent
        } else {
            Tone::Plain
        };
        let tip = disabled_action_tooltip(
            is_busy,
            game_launching,
            game_locked,
            item,
            conflict_names,
            true,
        );
        return Some(
            make(
                format!("{id_prefix}-install-{mod_id}"),
                "Install",
                tone,
                is_blocked(item) || action_disabled,
            )
            .when_some(tip, |b, tip| {
                b.tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
            })
            .on_click(move |_, _, cx| {
                let game_id = game_id.clone();
                let mod_id = mod_id.clone();
                install_view.update(cx, |this, cx| {
                    this.install_mod(game_id, mod_id, cx);
                });
            })
            .into_any_element(),
        );
    }

    if item.has_update && !is_blocked(item) {
        let update_view = view;
        let tone = if primary_cta {
            Tone::Accent
        } else {
            Tone::Plain
        };
        let tip = disabled_action_tooltip(
            is_busy,
            game_launching,
            game_locked,
            item,
            conflict_names,
            false,
        );
        return Some(
            make(
                format!("{id_prefix}-update-{mod_id}"),
                "Update",
                tone,
                action_disabled,
            )
            .when_some(tip, |b, tip| {
                b.tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
            })
            .on_click(move |_, _, cx| {
                let game_id = game_id.clone();
                let mod_id = mod_id.clone();
                update_view.update(cx, |this, cx| {
                    this.update_mod(game_id, mod_id, cx);
                });
            })
            .into_any_element(),
        );
    }

    if matches!(item.status, ModStatus::Drifted | ModStatus::MissingPayload) {
        let repair_view = view;
        let tip = disabled_action_tooltip(
            is_busy,
            game_launching,
            game_locked,
            item,
            conflict_names,
            false,
        );
        return Some(
            make(
                format!("{id_prefix}-repair-{mod_id}"),
                "Repair",
                Tone::Plain,
                action_disabled,
            )
            .when_some(tip, |b, tip| {
                b.tooltip(move |window, cx| controls::tooltip(tip.clone(), window, cx))
            })
            .on_click(move |_, _, cx| {
                let game_id = game_id.clone();
                let mod_id = mod_id.clone();
                repair_view.update(cx, |this, cx| {
                    this.repair_mod(game_id, mod_id, cx);
                });
            })
            .into_any_element(),
        );
    }

    None
}

/// Compute a window-space anchor for opening a context menu on a keyboard-focused mod row.
pub(crate) fn resolve_mod_row_menu_anchor(
    list_bounds: Bounds<Pixels>,
    scroll_y: Pixels,
    row_height: Pixels,
    row_index: usize,
) -> Point<Pixels> {
    let origin_x = f32::from(list_bounds.origin.x);
    let origin_y = f32::from(list_bounds.origin.y);
    let width = f32::from(list_bounds.size.width).max(0.0);
    let height = f32::from(list_bounds.size.height).max(0.0);
    if width <= 0.0 || height <= 0.0 {
        return list_bounds.origin;
    }

    let rh = f32::from(row_height).max(0.0);
    let x = origin_x + 24.0_f32.min(width * 0.5);
    let row_center_y = origin_y + f32::from(scroll_y) + rh * (row_index as f32 + 0.5);
    let list_bottom = origin_y + height;
    let min_y = (origin_y + rh * 0.5).min(list_bottom);
    let max_y = (list_bottom - rh * 0.5).max(min_y);
    point(px(x), px(row_center_y.clamp(min_y, max_y)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModListEmptyState {
    UpToDate,
    NoneInstalled,
    NoMatches { facets_only: bool },
}

pub(crate) fn resolve_mod_list_empty_state(
    filter: ModFilter,
    role_filter: crate::state::ModRoleFilter,
    state_filter: crate::state::ModStateFilter,
    search_query: &str,
) -> ModListEmptyState {
    let query_empty = search_query.trim().is_empty();
    let facets_default = role_filter == crate::state::ModRoleFilter::All
        && state_filter == crate::state::ModStateFilter::All;
    if filter == ModFilter::Updates && query_empty && facets_default {
        ModListEmptyState::UpToDate
    } else if filter == ModFilter::Installed && query_empty && facets_default {
        ModListEmptyState::NoneInstalled
    } else {
        ModListEmptyState::NoMatches {
            facets_only: query_empty && !facets_default,
        }
    }
}

pub fn render_mod_list(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    counts: crate::state::GameCounts,
    list_scroll: &UniformListScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let all_count = counts.all;
    let (
        catalog_loading,
        has_catalog,
        catalog_error,
        offline_error,
        filter,
        role_filter,
        state_filter,
        search_query,
        selected_id,
        focused_id,
        rows,
    ) = {
        let app = app_entity.read(cx);
        let active_game_id = app.active_game().map(|g| g.id.as_str());
        let rows: Arc<[MergedModItem]> = active_game_id
            .map(|gid| app.filtered_mods(gid))
            .unwrap_or_else(|| Arc::from(Vec::new()));
        let selected_id = if app.inspector_open {
            app.selected_mod_id.clone()
        } else {
            None
        };
        let focused_id = if app.keyboard_nav_active {
            app.focused_mod_id.clone()
        } else {
            None
        };
        (
            app.catalog_loading,
            app.catalog().is_some(),
            app.catalog_error.clone(),
            app.offline_error.clone(),
            app.filter,
            app.role_filter,
            app.state_filter,
            app.search_query.clone(),
            selected_id,
            focused_id,
            rows,
        )
    };

    let is_empty_or_offline =
        (!has_catalog && !catalog_loading) || (has_catalog && (all_count == 0 || rows.is_empty()));
    let empty_t = transition(
        ("mod-list-empty", "fade"),
        if is_empty_or_offline {
            1.0_f32
        } else {
            0.0_f32
        },
        motion::transition_med(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let p = theme::shell_palette(cx);

    let inner = if catalog_loading && !has_catalog {
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .children((0..SKELETON_ROW_COUNT).map(|ix| {
                h_flex()
                    .w_full()
                    .h(MOD_ROW_HEIGHT)
                    .px(px(16.0))
                    .gap(px(14.0))
                    .items_center()
                    .justify_between()
                    .relative()
                    .when(ix + 1 < SKELETON_ROW_COUNT, |this| {
                        this.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(66.0))
                                .right(px(16.0))
                                .h(px(1.0))
                                .bg(p.stroke),
                        )
                    })
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(14.0))
                            .items_center()
                            .child(
                                Skeleton::new()
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .rounded(theme::RADIUS_CARD)
                                    .flex_shrink_0(),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(
                                        Skeleton::new()
                                            .h(px(13.0))
                                            .w(px(if ix % 2 == 0 { 180.0 } else { 220.0 }))
                                            .rounded(theme::RADIUS_CONTROL),
                                    )
                                    .child(
                                        Skeleton::new()
                                            .h(px(11.0))
                                            .w(px(if ix % 2 == 0 { 290.0 } else { 230.0 }))
                                            .rounded(theme::RADIUS_CONTROL)
                                            .secondary(),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .flex_shrink_0()
                            .child(
                                Skeleton::new()
                                    .h(px(11.0))
                                    .w(px(46.0))
                                    .rounded(theme::RADIUS_CONTROL)
                                    .secondary(),
                            )
                            .child(
                                Skeleton::new()
                                    .h(px(24.0))
                                    .w(px(58.0))
                                    .rounded(theme::RADIUS_CONTROL),
                            ),
                    )
            }))
            .into_any_element()
    } else if !has_catalog && !catalog_loading {
        let error_msg = catalog_error.or(offline_error);
        let retry_view = view.clone();
        let settings_view = view;
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .p_8()
            .gap_3()
            .items_center()
            .justify_center()
            .opacity(empty_t)
            .child(
                Icon::new(IconName::WifiOff)
                    .size(px(22.0))
                    .text_color(p.faint),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(p.ink)
                    .child("Catalog unavailable"),
            )
            .when_some(error_msg, |this, err| {
                this.child(
                    div()
                        .max_w(px(420.0))
                        .text_center()
                        .text_size(px(12.0))
                        .text_color(p.muted)
                        .child(err),
                )
            })
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        controls::button(
                            "retry-catalog",
                            "Retry",
                            Some(IconName::RefreshCw),
                            Tone::Accent,
                            catalog_loading,
                            false,
                            &p,
                        )
                        .on_click(move |_, _, cx| {
                            retry_view.update(cx, |this, cx| {
                                this.refresh_catalog(true, cx);
                            });
                        }),
                    )
                    .child(
                        controls::button(
                            "offline-catalog-settings",
                            "Catalog settings",
                            Some(IconName::Settings),
                            Tone::Plain,
                            false,
                            false,
                            &p,
                        )
                        .on_click(move |_, _, cx| {
                            settings_view.update(cx, |this, cx| {
                                this.open_settings(cx);
                            });
                        }),
                    ),
            )
            .into_any_element()
    } else if all_count == 0 {
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .p_8()
            .gap_2p5()
            .items_center()
            .justify_center()
            .opacity(empty_t)
            .child(
                Icon::new(IconName::Package)
                    .size(px(22.0))
                    .text_color(p.faint),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.muted)
                    .child("No mods listed for this game yet."),
            )
            .into_any_element()
    } else if rows.is_empty() {
        let empty_state =
            resolve_mod_list_empty_state(filter, role_filter, state_filter, &search_query);
        let clear_view = view;
        let (empty_icon, icon_color, message, cta_label) = match empty_state {
            ModListEmptyState::UpToDate => (
                IconName::CircleCheck,
                p.success,
                "All mods are up to date",
                None,
            ),
            ModListEmptyState::NoneInstalled => (
                IconName::Package,
                p.faint,
                "No mods installed yet",
                Some("Browse all mods"),
            ),
            ModListEmptyState::NoMatches { facets_only } => (
                if facets_only {
                    IconName::ListFilter
                } else {
                    IconName::Search
                },
                p.faint,
                "No matching mods",
                Some("Reset filters"),
            ),
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .p_8()
            .gap_3()
            .items_center()
            .justify_center()
            .opacity(empty_t)
            .child(Icon::new(empty_icon).size(px(22.0)).text_color(icon_color))
            .child(div().text_size(px(13.0)).text_color(p.muted).child(message))
            .when_some(cta_label, |this, label| {
                this.child(
                    controls::button("clear-filters", label, None, Tone::Plain, false, false, &p)
                        .on_click(move |_, window, cx| {
                            clear_view.update(cx, |this, cx| {
                                this.clear_filters(window, cx);
                            });
                        }),
                )
            })
            .into_any_element()
    } else {
        let count = rows.len();
        let list_rows = Arc::clone(&rows);
        let list_app = app_entity.clone();
        let list_ops = ops_entity.clone();
        let list_view = view;

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .child(
                uniform_list("mod-list", count, move |range, window, cx| {
                    range
                        .filter_map(|ix| {
                            let item = list_rows.get(ix)?;
                            let (op, game_locked, game_launching, conflict_names) = {
                                let app = list_app.read(cx);
                                let ops = list_ops.read(cx);
                                let op = ops.op_for_game(&item.game_id, &item.id).cloned();
                                let game_locked = ops.is_game_locked(&item.game_id);
                                let game_launching = ops.is_launching(&item.game_id);
                                let conflict_names = if item.active_conflicts.is_empty() {
                                    Vec::new()
                                } else {
                                    item.active_conflicts
                                        .iter()
                                        .map(|id| app.mod_display_name(&item.game_id, id))
                                        .collect()
                                };
                                (op, game_locked, game_launching, conflict_names)
                            };
                            let snap = RowSnapshot {
                                item,
                                op,
                                game_locked,
                                game_launching,
                                conflict_names,
                                selected: selected_id.as_deref() == Some(item.id.as_str()),
                                keyboard_focused: focused_id.as_deref() == Some(item.id.as_str()),
                                is_last: ix + 1 == count,
                            };
                            Some(
                                render_mod_row(list_view.clone(), &snap, window, cx)
                                    .into_any_element(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(list_scroll)
                .size_full(),
            )
            .vertical_scrollbar(list_scroll)
            .into_any_element()
    };

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .flex()
        .flex_col()
        .child(inner)
}

fn render_mod_row(
    view: Entity<RainstallerWindow>,
    snap: &RowSnapshot<'_>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let p = theme::shell_palette(cx);
    let mono_family = cx.theme().mono_font_family.clone();

    let item = snap.item;
    let op = snap.op.as_ref();
    let is_busy = op.is_some();
    let has_progress = op.is_some_and(|op| op.progress.is_some());
    let is_downloading =
        has_progress || op.is_some_and(|op| op.stage.eq_ignore_ascii_case("downloading"));
    let is_installed = item.installed.is_some();
    let selected = snap.selected;
    let keyboard_focused = snap.keyboard_focused;

    let prog_op = transition(
        (SharedString::from(format!("row-prog-op-{}", item.id)), "op"),
        if op.is_some() { 1.0_f32 } else { 0.0_f32 },
        motion::transition_med(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let (tile_bg, tile_border, tile_fg) = match item.status {
        ModStatus::MissingPayload if is_installed => {
            (p.badge_danger_bg, p.banner_danger_border, p.danger)
        }
        ModStatus::Drifted if is_installed => {
            (p.banner_warning_bg, p.banner_warning_border, p.warning)
        }
        _ if item.enabled => (p.accent_soft_bg, p.stroke, p.accent),
        _ => (p.layer_strong, p.stroke, p.muted),
    };

    let (line2_text, line2_mono, line2_color) = if let Some(op) = op {
        (op_readout(op), true, p.accent)
    } else if item.unlisted {
        (
            "Removed from catalog · installed locally".to_string(),
            false,
            p.muted,
        )
    } else {
        (item.summary.clone(), false, p.muted)
    };

    let meta_text = if is_installed {
        state::format_version(item.installed_version.as_deref().unwrap_or(&item.version))
    } else if let Some(size) = item.download_size {
        state::format_bytes(size)
    } else {
        state::format_version(&item.version)
    };

    let row_view = view.clone();
    let row_mod_id = item.id.clone();
    let (_, switch_disabled) =
        row_controls_disabled(is_busy, snap.game_locked, is_blocked(item), item.enabled);
    let switch_tip = disabled_action_tooltip(
        is_busy,
        snap.game_launching,
        snap.game_locked,
        item,
        &snap.conflict_names,
        !item.enabled,
    );
    let action_btn = render_contextual_action(
        view.clone(),
        item,
        is_busy,
        is_downloading,
        snap.game_locked,
        snap.game_launching,
        &snap.conflict_names,
        "row",
        false,
        &p,
    );
    let switch_game_id = item.game_id.clone();
    let switch_mod_id = item.id.clone();
    let ctx_view = view.clone();
    let ctx_gid = item.game_id.clone();
    let ctx_mid = item.id.clone();
    let controls_view = view.clone();
    let switch_view = view;
    let selected_bg = p.selected_bg;
    let hover_bg = p.hover;
    let press_bg = p.press;

    h_flex()
        .id(SharedString::from(format!("mod-row-{}", item.id)))
        .relative()
        .w_full()
        .h(MOD_ROW_HEIGHT)
        .px(px(16.0))
        .gap(px(14.0))
        .items_center()
        .justify_between()
        .bg(if selected {
            selected_bg
        } else if keyboard_focused {
            hover_bg
        } else {
            Hsla::transparent_black()
        })
        .cursor_pointer()
        .hover(move |s| s.bg(if selected { selected_bg } else { hover_bg }))
        .active(move |s| s.bg(if selected { selected_bg } else { press_bg }))
        .when(keyboard_focused, |this| {
            this.child(
                div()
                    .absolute()
                    .inset(px(2.0))
                    .rounded(theme::RADIUS_CONTROL)
                    .border_1()
                    .border_color(p.accent),
            )
        })
        .when(selected, |this| {
            this.child(controls::selection_mark(p.accent))
        })
        .on_click(move |_, window, cx| {
            let mod_id = row_mod_id.clone();
            row_view.update(cx, |this, cx| {
                this.select_mod_from_pointer(mod_id, window, cx);
            });
        })
        .when(!snap.is_last && !selected, |this| {
            this.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(66.0))
                    .right(px(16.0))
                    .h(px(1.0))
                    .bg(p.stroke),
            )
        })
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(14.0))
                .items_center()
                .child(
                    h_flex()
                        .w(px(36.0))
                        .h(px(36.0))
                        .flex_shrink_0()
                        .rounded(theme::RADIUS_CARD)
                        .bg(tile_bg)
                        .border_1()
                        .border_color(tile_border)
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(role_icon(item.role.as_deref()))
                                .size(px(16.0))
                                .text_color(tile_fg),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.0))
                                        .font_weight(theme::LABEL_WEIGHT)
                                        .text_color(p.ink)
                                        .child(item.name.clone()),
                                )
                                .when_some(role_label(item.role.as_deref()), |this, label| {
                                    this.child(pill(label, p.badge_neutral_bg, p.badge_neutral_fg))
                                })
                                .when(is_installed && item.has_update, |this| {
                                    let from = state::format_version(
                                        item.installed_version.as_deref().unwrap_or(""),
                                    );
                                    let to = state::format_version(&item.version);
                                    this.child(mono_pill(
                                        format!("Update {from} → {to}"),
                                        p.badge_warning_bg,
                                        p.badge_warning_fg,
                                        cx,
                                    ))
                                })
                                .when(is_installed && item.status == ModStatus::Drifted, |this| {
                                    this.child(pill_with_tooltip(
                                        format!("row-drifted-pill-{}", item.id),
                                        "Drifted",
                                        p.badge_warning_bg,
                                        p.badge_warning_fg,
                                        mod_pill_tooltip(
                                            ModPillKind::Drifted,
                                            item,
                                            &snap.conflict_names,
                                        ),
                                    ))
                                })
                                .when(
                                    is_installed && item.status == ModStatus::MissingPayload,
                                    |this| {
                                        this.child(pill_with_tooltip(
                                            format!("row-missing-pill-{}", item.id),
                                            "Missing files",
                                            p.badge_danger_bg,
                                            p.badge_danger_fg,
                                            mod_pill_tooltip(
                                                ModPillKind::MissingPayload,
                                                item,
                                                &snap.conflict_names,
                                            ),
                                        ))
                                    },
                                )
                                .when(item.unlisted, |this| {
                                    this.child(pill_with_tooltip(
                                        format!("row-unlisted-pill-{}", item.id),
                                        "Unlisted",
                                        p.badge_warning_bg,
                                        p.badge_warning_fg,
                                        mod_pill_tooltip(
                                            ModPillKind::Unlisted,
                                            item,
                                            &snap.conflict_names,
                                        ),
                                    ))
                                })
                                .when(item.unsupported_strategy, |this| {
                                    this.child(pill_with_tooltip(
                                        format!("row-unsupported-pill-{}", item.id),
                                        "Unsupported",
                                        p.badge_warning_bg,
                                        p.badge_warning_fg,
                                        mod_pill_tooltip(
                                            ModPillKind::Unsupported,
                                            item,
                                            &snap.conflict_names,
                                        ),
                                    ))
                                })
                                .when(item.requires_app_update, |this| {
                                    this.child(pill_with_tooltip(
                                        format!("row-app-update-pill-{}", item.id),
                                        "Update app",
                                        p.badge_warning_bg,
                                        p.badge_warning_fg,
                                        mod_pill_tooltip(
                                            ModPillKind::RequiresAppUpdate,
                                            item,
                                            &snap.conflict_names,
                                        ),
                                    ))
                                })
                                .when(!item.active_conflicts.is_empty(), |this| {
                                    this.child(pill_with_tooltip(
                                        format!("row-conflicts-pill-{}", item.id),
                                        "Conflicts",
                                        p.badge_danger_bg,
                                        p.badge_danger_fg,
                                        mod_pill_tooltip(
                                            ModPillKind::Conflicts,
                                            item,
                                            &snap.conflict_names,
                                        ),
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.0))
                                .text_color(line2_color)
                                .when(line2_mono, |this| this.font_family(mono_family.clone()))
                                .child(line2_text),
                        ),
                ),
        )
        .child(
            h_flex()
                .gap(px(12.0))
                .items_center()
                .flex_shrink_0()
                .child(
                    div()
                        .font_family(mono_family)
                        .font_features(theme::tabular())
                        .text_size(px(12.0))
                        .text_color(p.faint)
                        .child(meta_text),
                )
                .when(action_btn.is_some() || is_installed, |this| {
                    this.child(
                        h_flex()
                            .id(SharedString::from(format!("mod-controls-{}", item.id)))
                            .gap(px(10.0))
                            .items_center()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                controls_view.update(cx, |this, cx| {
                                    this.clear_keyboard_nav(cx);
                                });
                                cx.stop_propagation();
                            })
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .when_some(action_btn, |this, btn| this.child(btn))
                            .when(is_installed, |this| {
                                this.child(
                                    controls::switch(
                                        SharedString::from(format!("sw-{}", item.id)),
                                        format!("Toggle {}", item.name),
                                        item.enabled,
                                        switch_disabled,
                                        move |enable, _, cx| {
                                            let game_id = switch_game_id.clone();
                                            let mod_id = switch_mod_id.clone();
                                            switch_view.update(cx, |this, cx| {
                                                this.toggle_mod(game_id, mod_id, enable, false, cx);
                                            });
                                        },
                                        window,
                                        cx,
                                    )
                                    .when_some(
                                        switch_tip,
                                        |s, tip| {
                                            s.tooltip(move |window, cx| {
                                                controls::tooltip(tip.clone(), window, cx)
                                            })
                                        },
                                    ),
                                )
                            }),
                    )
                })
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size(px(14.0))
                        .text_color(p.faint),
                ),
        )
        .when_some(op, |this, op| {
            this.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .opacity(prog_op)
                    .child(
                        Progress::new(SharedString::from(format!("mod-prog-{}", item.id)))
                            .with_size(Size::Size(px(2.0)))
                            .color(p.accent)
                            .value(op.percent as f32)
                            .loading(!has_progress),
                    ),
            )
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let items =
                build_mod_context_menu(ctx_view.clone(), ctx_gid.clone(), ctx_mid.clone(), cx);
            ctx_view.update(cx, |this, cx| {
                this.open_context_menu(event.position, items, window, cx);
            });
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_controls_lock_under_game_locked_while_keeping_cancel_active() {
        assert_eq!(
            row_controls_disabled(false, false, false, false),
            (false, false)
        );
        // Game locked by another mod's op disables both CTA and switch.
        assert_eq!(
            row_controls_disabled(false, true, false, true),
            (true, true)
        );
        // Active mod itself busy disables both CTA and switch (Cancel branch handled separately).
        assert_eq!(
            row_controls_disabled(true, false, false, true),
            (true, true)
        );
        // Blocked while disabled disables switch; blocked while enabled allows disabling unless locked.
        assert_eq!(
            row_controls_disabled(false, false, true, false),
            (false, true)
        );
        assert_eq!(
            row_controls_disabled(false, false, true, true),
            (false, false)
        );
        assert_eq!(row_controls_disabled(false, true, true, true), (true, true));
    }

    #[test]
    fn mod_context_menu_entries_not_installed_handles_idle_blocked_locked_and_downloading() {
        let idle = mod_context_menu_entries(&ModContextMenuInput {
            installed: false,
            enabled: false,
            has_update: false,
            blocked: false,
            mod_busy: false,
            mod_downloading: false,
            game_locked: false,
        });
        assert_eq!(
            idle,
            vec![
                ModContextMenuEntry::Install { disabled: false },
                ModContextMenuEntry::Inspect,
            ]
        );

        let blocked = mod_context_menu_entries(&ModContextMenuInput {
            installed: false,
            enabled: false,
            has_update: false,
            blocked: true,
            mod_busy: false,
            mod_downloading: false,
            game_locked: false,
        });
        assert_eq!(
            blocked,
            vec![
                ModContextMenuEntry::Install { disabled: true },
                ModContextMenuEntry::Inspect,
            ]
        );

        let locked = mod_context_menu_entries(&ModContextMenuInput {
            installed: false,
            enabled: false,
            has_update: false,
            blocked: false,
            mod_busy: false,
            mod_downloading: false,
            game_locked: true,
        });
        assert_eq!(
            locked,
            vec![
                ModContextMenuEntry::Install { disabled: true },
                ModContextMenuEntry::Inspect,
            ]
        );

        let downloading = mod_context_menu_entries(&ModContextMenuInput {
            installed: false,
            enabled: false,
            has_update: false,
            blocked: false,
            mod_busy: true,
            mod_downloading: true,
            game_locked: true,
        });
        assert_eq!(
            downloading,
            vec![
                ModContextMenuEntry::CancelDownload,
                ModContextMenuEntry::Inspect,
            ]
        );
    }

    #[test]
    fn mod_context_menu_entries_installed_exposes_repair_with_update_and_disabled_states() {
        let enabled_with_update = mod_context_menu_entries(&ModContextMenuInput {
            installed: true,
            enabled: true,
            has_update: true,
            blocked: false,
            mod_busy: false,
            mod_downloading: false,
            game_locked: false,
        });
        assert_eq!(
            enabled_with_update,
            vec![
                ModContextMenuEntry::Disable { disabled: false },
                ModContextMenuEntry::Update { disabled: false },
                ModContextMenuEntry::Inspect,
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Verify { disabled: false },
                ModContextMenuEntry::Repair { disabled: false },
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Uninstall { disabled: false },
            ]
        );

        let disabled_blocked = mod_context_menu_entries(&ModContextMenuInput {
            installed: true,
            enabled: false,
            has_update: true,
            blocked: true,
            mod_busy: false,
            mod_downloading: false,
            game_locked: false,
        });
        assert_eq!(
            disabled_blocked,
            vec![
                ModContextMenuEntry::Enable { disabled: true },
                ModContextMenuEntry::Update { disabled: true },
                ModContextMenuEntry::Inspect,
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Verify { disabled: false },
                ModContextMenuEntry::Repair { disabled: false },
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Uninstall { disabled: false },
            ]
        );

        let enabled_blocked = mod_context_menu_entries(&ModContextMenuInput {
            installed: true,
            enabled: true,
            has_update: false,
            blocked: true,
            mod_busy: false,
            mod_downloading: false,
            game_locked: false,
        });
        assert_eq!(
            enabled_blocked,
            vec![
                ModContextMenuEntry::Disable { disabled: false },
                ModContextMenuEntry::Inspect,
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Verify { disabled: false },
                ModContextMenuEntry::Repair { disabled: false },
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Uninstall { disabled: false },
            ]
        );

        let locked = mod_context_menu_entries(&ModContextMenuInput {
            installed: true,
            enabled: true,
            has_update: true,
            blocked: false,
            mod_busy: false,
            mod_downloading: false,
            game_locked: true,
        });
        assert_eq!(
            locked,
            vec![
                ModContextMenuEntry::Disable { disabled: true },
                ModContextMenuEntry::Update { disabled: true },
                ModContextMenuEntry::Inspect,
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Verify { disabled: true },
                ModContextMenuEntry::Repair { disabled: true },
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Uninstall { disabled: true },
            ]
        );

        let downloading = mod_context_menu_entries(&ModContextMenuInput {
            installed: true,
            enabled: true,
            has_update: true,
            blocked: false,
            mod_busy: true,
            mod_downloading: true,
            game_locked: true,
        });
        assert_eq!(
            downloading,
            vec![
                ModContextMenuEntry::CancelDownload,
                ModContextMenuEntry::Inspect,
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Verify { disabled: true },
                ModContextMenuEntry::Repair { disabled: true },
                ModContextMenuEntry::Separator,
                ModContextMenuEntry::Uninstall { disabled: true },
            ]
        );
    }

    fn test_mod_item() -> MergedModItem {
        MergedModItem {
            id: "mod-a".into(),
            game_id: "gtfo".into(),
            name: "Mod A".into(),
            summary: String::new(),
            description: None,
            author: None,
            version: "1.0.0".into(),
            installed_version: None,
            role: None,
            tags: Vec::new(),
            requires: Vec::new(),
            min_app_version: None,
            requires_app_update: false,
            recommends: Vec::new(),
            active_conflicts: Vec::new(),
            download_size: None,
            installed: None,
            enabled: false,
            status: ModStatus::Ok,
            has_update: false,
            unlisted: false,
            unsupported_strategy: false,
        }
    }

    #[test]
    fn mod_pill_tooltip_covers_all_blocked_and_status_pills() {
        let mut item = test_mod_item();
        assert_eq!(
            mod_pill_tooltip(ModPillKind::Drifted, &item, &[]),
            "Deployed files on disk differ from the tracked install. Repair or reinstall to reconcile."
        );
        assert_eq!(
            mod_pill_tooltip(ModPillKind::MissingPayload, &item, &[]),
            "Saved files for this disabled mod are missing from .rainstaller/disabled/. Repair or uninstall to resolve."
        );
        assert_eq!(
            mod_pill_tooltip(ModPillKind::Unlisted, &item, &[]),
            "No longer listed in the current catalog. Installed locally; you can still toggle or uninstall it."
        );
        assert_eq!(
            mod_pill_tooltip(ModPillKind::Unsupported, &item, &[]),
            "This mod's install method is not supported by this version of Rainstaller."
        );
        assert_eq!(
            mod_pill_tooltip(ModPillKind::RequiresAppUpdate, &item, &[]),
            "Requires a newer version of Rainstaller."
        );
        item.min_app_version = Some("0.2.0".into());
        assert_eq!(
            mod_pill_tooltip(ModPillKind::RequiresAppUpdate, &item, &[]),
            format!(
                "Requires Rainstaller v0.2.0 or newer (current: v{}).",
                state::normalize_version_tag(rainstaller_core::APP_VERSION)
            )
        );
        assert_eq!(
            mod_pill_tooltip(ModPillKind::Conflicts, &item, &["Alpha".into()]),
            "Conflicts with enabled mod: Alpha. Disable it first."
        );
        assert_eq!(
            mod_pill_tooltip(
                ModPillKind::Conflicts,
                &item,
                &["Alpha".into(), "Beta".into()]
            ),
            "Conflicts with enabled mods: Alpha, Beta. Disable them first."
        );
    }

    #[test]
    fn disabled_action_tooltip_priority_and_none_when_enabled() {
        let mut item = test_mod_item();
        assert_eq!(
            disabled_action_tooltip(false, false, false, &item, &[], true),
            None
        );

        item.requires_app_update = true;
        item.min_app_version = Some("0.2.0".into());
        item.unsupported_strategy = true;
        item.active_conflicts = vec!["alpha".into()];
        let conflicts = vec!["Alpha".to_string()];

        // Priority: launching > mod_busy > game_locked > requires_app_update > unsupported > conflicts.
        assert_eq!(
            disabled_action_tooltip(true, true, true, &item, &conflicts, true).as_deref(),
            Some("Wait for game launch to settle")
        );
        assert_eq!(
            disabled_action_tooltip(true, false, true, &item, &conflicts, true).as_deref(),
            Some("Wait for current mod operation to finish")
        );
        assert_eq!(
            disabled_action_tooltip(false, false, true, &item, &conflicts, true).as_deref(),
            Some("Wait for active mod operation to finish")
        );
        assert_eq!(
            disabled_action_tooltip(false, false, false, &item, &conflicts, true).as_deref(),
            Some("Requires Rainstaller v0.2.0 or newer")
        );

        item.requires_app_update = false;
        assert_eq!(
            disabled_action_tooltip(false, false, false, &item, &conflicts, true).as_deref(),
            Some("Install method is not supported by this version of Rainstaller")
        );

        item.unsupported_strategy = false;
        assert_eq!(
            disabled_action_tooltip(false, false, false, &item, &conflicts, true).as_deref(),
            Some("Conflicts with Alpha — disable it first")
        );
        assert_eq!(
            disabled_action_tooltip(
                false,
                false,
                false,
                &item,
                &["Alpha".into(), "Beta".into()],
                true
            )
            .as_deref(),
            Some("Conflicts with Alpha, Beta — disable conflicting mods first")
        );

        // When check_blocked is false (e.g. enabled mod's disable switch or Maintenance),
        // blocked flags do not produce a disabled tooltip.
        assert_eq!(
            disabled_action_tooltip(false, false, false, &item, &conflicts, false),
            None
        );
        assert_eq!(
            disabled_action_tooltip(false, false, true, &item, &conflicts, false).as_deref(),
            Some("Wait for active mod operation to finish")
        );
    }

    #[test]
    fn empty_state_gates_installed_and_updates_when_facets_narrow_list() {
        use crate::state::{ModRoleFilter, ModStateFilter};

        assert_eq!(
            resolve_mod_list_empty_state(
                ModFilter::Updates,
                ModRoleFilter::All,
                ModStateFilter::All,
                "",
            ),
            ModListEmptyState::UpToDate
        );
        assert_eq!(
            resolve_mod_list_empty_state(
                ModFilter::Installed,
                ModRoleFilter::All,
                ModStateFilter::All,
                "   ",
            ),
            ModListEmptyState::NoneInstalled
        );
        assert_eq!(
            resolve_mod_list_empty_state(
                ModFilter::Updates,
                ModRoleFilter::ModsOnly,
                ModStateFilter::All,
                "",
            ),
            ModListEmptyState::NoMatches { facets_only: true }
        );
        assert_eq!(
            resolve_mod_list_empty_state(
                ModFilter::Installed,
                ModRoleFilter::All,
                ModStateFilter::NeedsAttention,
                "",
            ),
            ModListEmptyState::NoMatches { facets_only: true }
        );
        assert_eq!(
            resolve_mod_list_empty_state(
                ModFilter::All,
                ModRoleFilter::All,
                ModStateFilter::All,
                "missing",
            ),
            ModListEmptyState::NoMatches { facets_only: false }
        );
    }

    #[test]
    fn resolve_mod_row_menu_anchor_computes_visible_and_clamped_row_positions() {
        let bounds = gpui_kit::Bounds::new(
            gpui_kit::point(px(200.0), px(120.0)),
            gpui_kit::size(px(640.0), px(370.0)),
        );

        // Top row at zero scroll: indented from left edge, vertically centered on row 0.
        let top = resolve_mod_row_menu_anchor(bounds, px(0.0), MOD_ROW_HEIGHT, 0);
        assert_eq!(top, gpui_kit::point(px(224.0), px(120.0 + 37.0)));

        // Row 3 with 2 rows scrolled off the top (-148px): lands at row slot 1.
        let scrolled = resolve_mod_row_menu_anchor(bounds, px(-148.0), MOD_ROW_HEIGHT, 3);
        assert_eq!(
            scrolled,
            gpui_kit::point(px(224.0), px(120.0 + 74.0 + 37.0))
        );

        // Row above the viewport clamps to the top row slot.
        let above = resolve_mod_row_menu_anchor(bounds, px(-370.0), MOD_ROW_HEIGHT, 1);
        assert_eq!(above, gpui_kit::point(px(224.0), px(120.0 + 37.0)));

        // Row below the viewport clamps to the bottom row slot.
        let below = resolve_mod_row_menu_anchor(bounds, px(0.0), MOD_ROW_HEIGHT, 20);
        assert_eq!(below, gpui_kit::point(px(224.0), px(490.0 - 37.0)));

        // Zero-sized bounds stay at origin without panicking.
        let empty = gpui_kit::Bounds::new(
            gpui_kit::point(px(40.0), px(60.0)),
            gpui_kit::size(px(0.0), px(0.0)),
        );
        assert_eq!(
            resolve_mod_row_menu_anchor(empty, px(0.0), MOD_ROW_HEIGHT, 2),
            gpui_kit::point(px(40.0), px(60.0))
        );
    }
}
