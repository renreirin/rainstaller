mod cards;

use std::{collections::HashMap, path::Path};

use gpui_kit::{
    AnyElement, App, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window,
    assets::IconName,
    base::{FocusTrapElement as _, Presence, motion::transition},
    component::{ActiveTheme as _, Icon, h_flex, scroll::ScrollableElement as _, v_flex},
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::ModStatus;

use crate::{
    controls::{self, Tone},
    mod_list, motion,
    state::{self, AppModel, MergedModItem, OpsModel},
    theme,
    window::RainstallerWindow,
};

pub const INSPECTOR_WIDTH: Pixels = px(360.0);
pub const INSPECTOR_OVERLAY_CENTER: f32 = 860.0;
pub const INSPECTOR_OVERLAY_ENTER: f32 = 848.0;
pub const INSPECTOR_OVERLAY_EXIT: f32 = 872.0;

pub fn resolve_inspector_overlay_mode(current: Option<bool>, content_width: f32) -> bool {
    if !content_width.is_finite() || content_width <= 0.0 {
        return current.unwrap_or(false);
    }
    match current {
        None => content_width < INSPECTOR_OVERLAY_CENTER,
        Some(false) => content_width < INSPECTOR_OVERLAY_ENTER,
        Some(true) => content_width < INSPECTOR_OVERLAY_EXIT,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayFocusTransition {
    None,
    CaptureAndFocusOverlay,
    RestoreAndClearReturn,
    ClearReturnOnly,
}

/// Resolve focus handoff for the narrow-viewport overlay inspector across open, nested modal,
/// resize-to-side-by-side, and close transitions.
pub fn resolve_overlay_focus_transition(
    was_active: bool,
    now_overlay_open: bool,
    inspector_still_open: bool,
    dialog_open: bool,
) -> OverlayFocusTransition {
    if !was_active && now_overlay_open && !dialog_open {
        OverlayFocusTransition::CaptureAndFocusOverlay
    } else if was_active && !now_overlay_open {
        if !inspector_still_open && !dialog_open {
            OverlayFocusTransition::RestoreAndClearReturn
        } else {
            OverlayFocusTransition::ClearReturnOnly
        }
    } else {
        OverlayFocusTransition::None
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_inspector(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    files_open: bool,
    overlay: bool,
    overlay_focus: &FocusHandle,
    close_focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let (want_open, has_selected) = {
        let app = app_entity.read(cx);
        let has_selected = app.has_selected_mod();
        (app.inspector_open && has_selected, has_selected)
    };
    let presence = Presence::new("mod-inspector", want_open)
        .transition(motion::transition_slow(cx))
        .sample(window, cx);
    if !presence.should_render() || !has_selected {
        return None;
    }
    let progress = presence.progress.clamp(0.0, 1.0);

    let (
        item,
        op,
        game_dir,
        game_locked,
        game_launching,
        dep_lookup,
        verify_result,
        app_update_status,
    ) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let game_id = app.selected_game_id.as_deref()?;
        let mod_id = app.selected_mod_id.as_deref()?;
        let merged = app.merged_mods(game_id);
        let item = merged.iter().find(|m| m.id == mod_id)?.clone();
        let folder = app.folder_info(&item.game_id);
        let game_dir = folder
            .is_verified()
            .then(|| folder.active_path().map(Path::to_path_buf))
            .flatten();
        let op = ops.op_for_game(&item.game_id, &item.id).cloned();
        let game_locked = ops.is_game_locked(&item.game_id);
        let game_launching = ops.is_launching(&item.game_id);
        let dep_lookup: HashMap<String, MergedModItem> = if item.requires.is_empty()
            && item.recommends.is_empty()
            && item.active_conflicts.is_empty()
        {
            HashMap::new()
        } else {
            merged
                .iter()
                .filter(|m| m.id != item.id)
                .map(|m| (m.id.clone(), m.clone()))
                .collect()
        };
        let verify_result = app.verify_result(&item.game_id, &item.id).cloned();
        let app_update_status = app.app_update_status.clone();
        (
            item,
            op,
            game_dir,
            game_locked,
            game_launching,
            dep_lookup,
            verify_result,
            app_update_status,
        )
    };
    let op = op.as_ref();
    let verify_result = verify_result.as_ref();
    let med = motion::transition_med();
    let prog_op = transition(
        (
            SharedString::from(format!("insp-prog-op-{}", item.id)),
            "op",
        ),
        if op.is_some() { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let files_t = transition(
        (
            SharedString::from(format!("insp-files-{}", item.id)),
            "fade",
        ),
        if files_open { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let verify_t = transition(
        (
            SharedString::from(format!("insp-verify-{}", item.id)),
            "fade",
        ),
        if verify_result.is_some() {
            1.0_f32
        } else {
            0.0_f32
        },
        med,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let p = theme::shell_palette(cx);
    let mono_family = cx.theme().mono_font_family.clone();

    let is_busy = op.is_some();
    let (action_disabled, switch_disabled) = mod_list::row_controls_disabled(
        is_busy,
        game_locked,
        mod_list::is_blocked(&item),
        item.enabled,
    );
    let is_installed = item.installed.is_some();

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

    let version_line = if item.has_update && is_installed {
        let from = state::format_version(item.installed_version.as_deref().unwrap_or(""));
        let to = state::format_version(&item.version);
        format!("{from} → {to}")
    } else {
        state::format_version(
            item.installed_version
                .as_deref()
                .unwrap_or(item.version.as_str()),
        )
    };

    let conflict_names: Vec<String> = if item.active_conflicts.is_empty() {
        Vec::new()
    } else {
        item.active_conflicts
            .iter()
            .map(|id| {
                dep_lookup
                    .get(id)
                    .map_or_else(|| id.clone(), |m| m.name.clone())
            })
            .collect()
    };
    let switch_tip = mod_list::disabled_action_tooltip(
        is_busy,
        game_launching,
        game_locked,
        &item,
        &conflict_names,
        !item.enabled,
    );
    let maint_disabled_tip = mod_list::disabled_action_tooltip(
        is_busy,
        game_launching,
        game_locked,
        &item,
        &conflict_names,
        false,
    );
    let close_view = view.clone();
    let scrim_view = view.clone();

    let header = v_flex()
        .flex_shrink_0()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(12.0))
        .gap(px(10.0))
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(12.0))
                        .items_start()
                        .child(
                            h_flex()
                                .w(px(38.0))
                                .h(px(38.0))
                                .flex_shrink_0()
                                .rounded(theme::RADIUS_CARD)
                                .bg(tile_bg)
                                .border_1()
                                .border_color(tile_border)
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(mod_list::role_icon(item.role.as_deref()))
                                        .size(px(18.0))
                                        .text_color(tile_fg),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .font_family(theme::DISPLAY_FONT)
                                        .text_size(px(18.0))
                                        .font_weight(theme::LABEL_WEIGHT)
                                        .text_color(p.ink)
                                        .child(item.name.clone()),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .when_some(
                                            item.author.as_deref().filter(|a| !a.trim().is_empty()),
                                            |this, author| {
                                                this.child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(p.muted)
                                                        .child(author.to_string()),
                                                )
                                            },
                                        )
                                        .child(
                                            div()
                                                .font_family(mono_family.clone())
                                                .font_features(theme::tabular())
                                                .text_size(px(12.0))
                                                .text_color(p.muted)
                                                .child(version_line),
                                        ),
                                ),
                        ),
                )
                .child(
                    controls::button_small_motion(
                        "close-inspector",
                        "",
                        Some(IconName::Close),
                        "insp-close",
                        Tone::Ghost,
                        false,
                        false,
                        &p,
                    )
                    .track_focus(close_focus)
                    .accessibility_label("Close inspector")
                    .tooltip(|window, cx| controls::tooltip("Close inspector (Esc)", window, cx))
                    .on_click(move |_, window, cx| {
                        close_view.update(cx, |this, cx| {
                            this.close_inspector(window, cx);
                        });
                    }),
                ),
        )
        .child(
            h_flex()
                .gap(px(5.0))
                .flex_wrap()
                .when_some(mod_list::role_label(item.role.as_deref()), |this, label| {
                    this.child(mod_list::pill(
                        label,
                        p.badge_neutral_bg,
                        p.badge_neutral_fg,
                    ))
                })
                .when(is_installed && item.status == ModStatus::Ok, |this| {
                    if item.enabled {
                        this.child(mod_list::pill(
                            "Enabled",
                            p.badge_success_bg,
                            p.badge_success_fg,
                        ))
                    } else {
                        this.child(mod_list::pill(
                            "Disabled",
                            p.badge_neutral_bg,
                            p.badge_neutral_fg,
                        ))
                    }
                })
                .when(is_installed && item.status == ModStatus::Drifted, |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-drifted-pill-{}", item.id),
                        "Drifted",
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Drifted,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(
                    is_installed && item.status == ModStatus::MissingPayload,
                    |this| {
                        this.child(mod_list::pill_with_tooltip(
                            format!("insp-missing-pill-{}", item.id),
                            "Missing files",
                            p.badge_danger_bg,
                            p.badge_danger_fg,
                            mod_list::mod_pill_tooltip(
                                mod_list::ModPillKind::MissingPayload,
                                &item,
                                &conflict_names,
                            ),
                        ))
                    },
                )
                .when(item.unlisted, |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-unlisted-pill-{}", item.id),
                        "Unlisted",
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Unlisted,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(item.unsupported_strategy, |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-unsupported-pill-{}", item.id),
                        "Unsupported",
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Unsupported,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(item.requires_app_update, |this| {
                    let label = match item.min_app_version.as_deref() {
                        Some(v) if !v.is_empty() => format!("Requires v{v}"),
                        _ => "Update app".into(),
                    };
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-app-update-pill-{}", item.id),
                        label,
                        p.badge_warning_bg,
                        p.badge_warning_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::RequiresAppUpdate,
                            &item,
                            &conflict_names,
                        ),
                    ))
                })
                .when(!item.active_conflicts.is_empty(), |this| {
                    this.child(mod_list::pill_with_tooltip(
                        format!("insp-conflicts-pill-{}", item.id),
                        "Conflicts",
                        p.badge_danger_bg,
                        p.badge_danger_fg,
                        mod_list::mod_pill_tooltip(
                            mod_list::ModPillKind::Conflicts,
                            &item,
                            &conflict_names,
                        ),
                    ))
                }),
        );

    let card_ctx = cards::CardContext {
        view: &view,
        item: &item,
        op,
        game_dir: game_dir.as_deref(),
        dep_lookup: &dep_lookup,
        conflict_names: &conflict_names,
        game_locked,
        game_launching,
        p: &p,
        mono_family: &mono_family,
    };

    let status_card =
        cards::render_status_card(&card_ctx, prog_op, switch_disabled, switch_tip, window, cx);
    let app_update_banner = cards::render_app_update_banner(&card_ctx, &app_update_status);
    let conflicts_banner = cards::render_conflicts_banner(&card_ctx);
    let about_card = cards::render_about_card(&card_ctx);
    let deps_card = cards::render_deps_card(&card_ctx, cx);
    let recommends_card = cards::render_recommends_card(&card_ctx, cx);
    let files_card = cards::render_files_card(&card_ctx, files_open, files_t, cx);
    let maintenance_card = cards::render_maintenance_card(
        &card_ctx,
        verify_result,
        verify_t,
        action_disabled,
        maint_disabled_tip,
    );

    let scroll_body = v_flex()
        .id("inspector-scroll")
        .flex_1()
        .min_h_0()
        .px(px(16.0))
        .pb(px(16.0))
        .gap(px(8.0))
        .overflow_y_scrollbar()
        .child(status_card)
        .when_some(app_update_banner, |this, el| this.child(el))
        .when_some(conflicts_banner, |this, el| this.child(el))
        .child(about_card)
        .when_some(deps_card, |this, el| this.child(el))
        .when_some(recommends_card, |this, el| this.child(el))
        .when_some(files_card, |this, el| this.child(el))
        .when_some(maintenance_card, |this, el| this.child(el));

    if overlay {
        let pane_label = SharedString::from(format!("{} details", item.name));
        let pane = v_flex()
            .absolute()
            .top_0()
            .bottom_0()
            .right(INSPECTOR_WIDTH * (progress - 1.0))
            .w(INSPECTOR_WIDTH)
            .min_h_0()
            .bg(p.flyout)
            .border_l_1()
            .border_color(p.stroke_strong)
            .shadow(controls::overlay_inspector_shadow(p.is_dark, progress))
            .when(want_open, |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .child(header)
            .child(scroll_body);
        let pane_el = if want_open {
            pane.id("inspector-overlay-host")
                .role(Role::Dialog)
                .aria_label(pane_label)
                .focus_trap("inspector-overlay-pane", overlay_focus)
                .into_any_element()
        } else {
            pane.id("inspector-overlay-pane").into_any_element()
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("inspector-scrim")
                        .absolute()
                        .inset_0()
                        .bg(p.scrim.opacity(progress))
                        .when(want_open, |d| {
                            d.occlude()
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    scrim_view.update(cx, |this, cx| {
                                        this.close_inspector(window, cx);
                                    });
                                })
                        }),
                )
                .child(pane_el)
                .into_any_element(),
        )
    } else {
        Some(
            div()
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .overflow_hidden()
                .w(INSPECTOR_WIDTH * progress)
                .opacity(progress)
                .child(
                    v_flex()
                        .track_focus(overlay_focus)
                        .w(INSPECTOR_WIDTH)
                        .flex_shrink_0()
                        .h_full()
                        .min_h_0()
                        .border_l_1()
                        .border_color(p.stroke)
                        .child(header)
                        .child(scroll_body),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::cards::{AppUpdateCtaAction, AppUpdateCtaState, app_update_cta_state};
    use super::*;

    #[test]
    fn overlay_mode_hysteresis_handles_initial_deadband_and_invalid_widths() {
        assert!(resolve_inspector_overlay_mode(None, 859.9));
        assert!(!resolve_inspector_overlay_mode(None, 860.0));

        assert!(resolve_inspector_overlay_mode(Some(false), 847.9));
        assert!(!resolve_inspector_overlay_mode(Some(false), 848.0));
        assert!(!resolve_inspector_overlay_mode(Some(false), 860.0));
        assert!(!resolve_inspector_overlay_mode(Some(false), 871.9));

        assert!(resolve_inspector_overlay_mode(Some(true), 848.0));
        assert!(resolve_inspector_overlay_mode(Some(true), 860.0));
        assert!(resolve_inspector_overlay_mode(Some(true), 871.9));
        assert!(!resolve_inspector_overlay_mode(Some(true), 872.0));

        assert!(!resolve_inspector_overlay_mode(None, 0.0));
        assert!(resolve_inspector_overlay_mode(Some(true), 0.0));
        assert!(!resolve_inspector_overlay_mode(Some(false), f32::NAN));
        assert!(resolve_inspector_overlay_mode(Some(true), -50.0));
    }

    #[test]
    fn app_update_cta_state_maps_all_update_statuses() {
        use rainstaller_core::{AppUpdateStatus, PendingUpdate, UpdateInfo};

        let info = UpdateInfo {
            current_version: "0.1.6".into(),
            latest_version: "0.2.0".into(),
            has_update: true,
            ..Default::default()
        };
        let pending = PendingUpdate {
            version: "0.2.0".into(),
            sha256: "a".repeat(64),
            size_bytes: 1024,
            exe_filename: "Rainstaller-0.2.0.exe".into(),
            notes: String::new(),
            published_at: None,
            release_url: String::new(),
        };

        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Idle),
            AppUpdateCtaState {
                label: "Check for updates",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::CheckForUpdate,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::UpToDate { checked_at: None }),
            AppUpdateCtaState {
                label: "Check for updates",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::CheckForUpdate,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Checking),
            AppUpdateCtaState {
                label: "Checking…",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: true,
                disabled: true,
                action: AppUpdateCtaAction::None,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Available(info.clone())),
            AppUpdateCtaState {
                label: "View update",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Accent,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Downloading {
                info: info.clone(),
                downloaded: 50,
                total: Some(100),
            }),
            AppUpdateCtaState {
                label: "View download",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Ready(pending)),
            AppUpdateCtaState {
                label: "Restart to update",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Accent,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Installing),
            AppUpdateCtaState {
                label: "Installing…",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Plain,
                loading: true,
                disabled: true,
                action: AppUpdateCtaAction::None,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Failed {
                message: "dl failed".into(),
                retryable_info: Some(info),
            }),
            AppUpdateCtaState {
                label: "View update",
                icon: IconName::ArrowDownToLine,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::OpenUpdateDialog,
            }
        );
        assert_eq!(
            app_update_cta_state(&AppUpdateStatus::Failed {
                message: "offline".into(),
                retryable_info: None,
            }),
            AppUpdateCtaState {
                label: "Retry update check",
                icon: IconName::RefreshCw,
                tone: Tone::Plain,
                loading: false,
                disabled: false,
                action: AppUpdateCtaAction::CheckForUpdate,
            }
        );
    }

    #[test]
    fn overlay_focus_transition_tracks_open_nested_dialog_resize_and_close() {
        // Opening in overlay mode with no modal captures return focus and enters the drawer.
        assert_eq!(
            resolve_overlay_focus_transition(false, true, true, false),
            OverlayFocusTransition::CaptureAndFocusOverlay
        );
        // Opening while a modal dialog is still dismissing defers until the dialog closes.
        assert_eq!(
            resolve_overlay_focus_transition(false, true, true, true),
            OverlayFocusTransition::None
        );
        // Opening a modal dialog on top of an active overlay preserves return focus.
        assert_eq!(
            resolve_overlay_focus_transition(true, true, true, true),
            OverlayFocusTransition::None
        );
        // Staying open in overlay mode is a no-op.
        assert_eq!(
            resolve_overlay_focus_transition(true, true, true, false),
            OverlayFocusTransition::None
        );
        // Closing the overlay drawer restores saved return focus.
        assert_eq!(
            resolve_overlay_focus_transition(true, false, false, false),
            OverlayFocusTransition::RestoreAndClearReturn
        );
        // Resizing wider into side-by-side mode clears return focus without yanking focus out.
        assert_eq!(
            resolve_overlay_focus_transition(true, false, true, false),
            OverlayFocusTransition::ClearReturnOnly
        );
        // Closing while a modal dialog took focus clears return focus without stealing from dialog.
        assert_eq!(
            resolve_overlay_focus_transition(true, false, false, true),
            OverlayFocusTransition::ClearReturnOnly
        );
    }

    #[test]
    fn inspector_card_interactive_surfaces_use_base_button_and_aria_expanded() {
        let src = include_str!("cards.rs");
        assert!(
            !src.contains("insp-conflict-disable-wrap-"),
            "conflict inspect and disable actions must be sibling buttons, not nested"
        );
        assert!(
            src.contains(".aria_expanded(files_open)"),
            "insp-files-toggle-* must expose aria_expanded(files_open)"
        );
        assert!(
            src.contains("MotionReveal::new("),
            "insp-files-toggle-* body must use MotionReveal for clipped height reveal"
        );
        for prefix in [
            "insp-dep",
            "insp-rec",
            "insp-conflict-",
            "insp-files-toggle-",
        ] {
            assert!(
                src.contains(prefix),
                "expected inspector surface prefix `{prefix}` in inspector/cards.rs"
            );
        }
        let base_buttons = src.matches("BaseButton::new(").count();
        let control_buttons = src.matches("controls::button(").count()
            + src.matches("controls::button_motion(").count()
            + src.matches("controls::button_small(").count()
            + src.matches("controls::button_small_motion(").count();
        let on_clicks = src.matches(".on_click(").count();
        assert!(
            base_buttons >= 3,
            "expected BaseButton for related-mod rows, conflict inspect, and files toggle; found {base_buttons}"
        );
        assert_eq!(
            on_clicks,
            base_buttons + control_buttons,
            "every .on_click in inspector/cards.rs must belong to BaseButton or controls::button*"
        );
        assert_eq!(
            src.matches(".focus_visible(").count(),
            base_buttons,
            "every BaseButton in inspector/cards.rs must define a focus_visible ring"
        );
        assert_eq!(
            src.matches(".accessibility_label(").count(),
            base_buttons,
            "every BaseButton in inspector/cards.rs must define an accessibility_label"
        );
    }

    #[test]
    fn files_toggle_aria_label_reflects_count_and_expanded_state() {
        assert_eq!(
            cards::files_toggle_aria_label(0, false),
            "Expand deployed files (0 files)"
        );
        assert_eq!(
            cards::files_toggle_aria_label(1, false),
            "Expand deployed files (1 file)"
        );
        assert_eq!(
            cards::files_toggle_aria_label(1, true),
            "Collapse deployed files (1 file)"
        );
        assert_eq!(
            cards::files_toggle_aria_label(4, true),
            "Collapse deployed files (4 files)"
        );
    }
}
