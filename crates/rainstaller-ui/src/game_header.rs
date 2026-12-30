use std::path::Path;

use gpui_kit::{
    App, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    base::motion::transition,
    component::{ActiveTheme as _, Icon, h_flex, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::CatalogSource;

use crate::{
    controls::{self, Tone},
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
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (
        game_id,
        title,
        counts,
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
        let counts = game_id
            .as_deref()
            .map(|id| app.counts_for_game(id))
            .unwrap_or_default();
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
            counts,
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

    let med = theme::transition_med();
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
    let (copy_loadout_disabled, copy_loadout_tip) =
        copy_loadout_button_state(enabled_catalog_mods, game_busy, is_launching);
    let (import_loadout_disabled, import_loadout_tip) =
        import_loadout_button_state(game_busy, is_launching);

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

                    this.child(
                        h_flex()
                            .min_w_0()
                            .gap(px(4.0))
                            .items_center()
                            .child(
                                h_flex()
                                    .id(SharedString::from(format!("folder-chip-{gid}")))
                                    .relative()
                                    .min_w_0()
                                    .h(px(28.0))
                                    .gap(px(7.0))
                                    .px(px(10.0))
                                    .rounded(theme::RADIUS_CONTROL)
                                    .bg(p.control_face)
                                    .border_1()
                                    .border_color(p.stroke)
                                    .items_center()
                                    .when(chip_disabled, |s| s.opacity(0.45))
                                    .when(!chip_disabled, |s| {
                                        s.cursor_pointer()
                                            .hover(move |s| s.bg(control_hover))
                                            .active(move |s| s.bg(press))
                                    })
                                    .child(controls::control_edge(&p))
                                    .tooltip(move |window, cx| {
                                        controls::tooltip(chip_tip.clone(), window, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .when(!chip_disabled, |s| {
                                        s.on_click(move |_, window, cx| {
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
                                        this.child(
                                            Icon::new(IconName::ExternalLink)
                                                .size(px(12.0))
                                                .flex_shrink_0()
                                                .text_color(p.faint),
                                        )
                                    }),
                            )
                            .child(
                                controls::button_small(
                                    SharedString::from(format!("folder-pick-{gid}")),
                                    "",
                                    Some(if has_path {
                                        IconName::Pencil
                                    } else {
                                        IconName::FolderOpen
                                    }),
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
                            ),
                    )
                }),
        )
        .child(
            h_flex()
                .gap(px(8.0))
                .items_center()
                .flex_shrink_0()
                .child(
                    controls::button(
                        "refresh-catalog",
                        "Refresh",
                        Some(IconName::RefreshCw),
                        Tone::Plain,
                        catalog_loading,
                        false,
                        &p,
                    )
                    .tooltip(|window, cx| controls::tooltip("Refresh catalog (Ctrl+R)", window, cx))
                    .on_click(move |_, _, cx| {
                        refresh_view.update(cx, |this, cx| {
                            this.refresh_catalog(true, cx);
                        });
                    }),
                )
                .when_some(game_id.clone(), |this, gid| {
                    let copy_gid = gid.clone();
                    this.child(
                        controls::button(
                            SharedString::from(format!("copy-loadout-{gid}")),
                            "",
                            Some(IconName::Share2),
                            Tone::Plain,
                            false,
                            copy_loadout_disabled,
                            &p,
                        )
                        .accessibility_label("Copy loadout")
                        .tooltip(move |window, cx| controls::tooltip(copy_loadout_tip, window, cx))
                        .on_click(move |_, _, cx| {
                            let gid = copy_gid.clone();
                            copy_loadout_view.update(cx, |this, cx| {
                                this.copy_game_loadout(gid, cx);
                            });
                        }),
                    )
                    .child(
                        controls::button(
                            SharedString::from(format!("import-loadout-{gid}")),
                            "",
                            Some(IconName::Import),
                            Tone::Plain,
                            false,
                            import_loadout_disabled,
                            &p,
                        )
                        .accessibility_label("Import loadout")
                        .tooltip(move |window, cx| {
                            controls::tooltip(import_loadout_tip, window, cx)
                        })
                        .on_click(move |_, window, cx| {
                            import_loadout_view.update(cx, |this, cx| {
                                this.open_import_loadout_dialog(window, cx);
                            });
                        }),
                    )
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
                        controls::button(
                            SharedString::from(btn_id),
                            label,
                            icon,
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
                                VanillaAction::Restore(_) => this.restore_vanilla_snapshot(gid, cx),
                            });
                        }),
                    )
                })
                .when_some(play_game_id, |this, gid| {
                    this.child(
                        controls::button(
                            SharedString::from(format!("game-play-{gid}")),
                            "Play",
                            Some(IconName::Play),
                            play_tone,
                            is_launching,
                            play_disabled,
                            &p,
                        )
                        .tooltip(move |window, cx| controls::tooltip(play_tip.clone(), window, cx))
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
                    let btn = match update_all_state {
                        UpdateAllButtonState::Idle { updates, disabled } => controls::button(
                            "update-all",
                            format!("Update All ({updates})"),
                            Some(IconName::ArrowDownToLine),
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
                        }),
                        UpdateAllButtonState::Cancel => controls::button(
                            "update-all",
                            "Cancel",
                            Some(IconName::X),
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
}
