use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui_kit::{
    App, Entity, FocusHandle, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _,
        dialog::{Dialog, DialogId},
        h_flex,
        progress::Progress,
        scroll::ScrollableElement as _,
        v_flex,
    },
    div, img,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus};

use crate::{
    APP_ICON_ASSET_PATH,
    controls::{self, Tone},
    release_notes,
    state::{UpdateDialogMode, format_bytes, normalize_version_tag},
    theme::{self, ShellPalette},
    window::RainstallerWindow,
};

const BUSY_MOD_OPS_HINT: &str = "Finish active mod operations before restarting.";
const GITHUB_RELEASE_TAG_BASE: &str = "https://github.com/renreirin/Rainstaller/releases/tag/v";

#[derive(Clone, Debug, PartialEq, Eq)]
struct WhatsNewPresentation {
    title: String,
    empty_notes_message: String,
    github_url: Option<String>,
    close_label: &'static str,
}

fn resolve_whats_new_presentation(raw_version: &str, just_updated: bool) -> WhatsNewPresentation {
    let ver = normalize_version_tag(raw_version);
    let title = match (just_updated, ver.is_empty()) {
        (true, true) => "Updated Rainstaller".to_string(),
        (true, false) => format!("Updated to Rainstaller v{ver}"),
        (false, true) => "Rainstaller".to_string(),
        (false, false) => format!("Rainstaller v{ver}"),
    };
    let empty_notes_message = if !just_updated && !ver.is_empty() {
        format!(
            "No cached release notes for Rainstaller v{ver}. Open GitHub Releases to view the changelog."
        )
    } else {
        "No release notes provided.".to_string()
    };
    let github_url = (!ver.is_empty())
        .then(|| format!("{GITHUB_RELEASE_TAG_BASE}{ver}"))
        .filter(|url| release_notes::is_safe_release_note_url(url));
    let close_label = if just_updated { "Got it" } else { "Close" };

    WhatsNewPresentation {
        title,
        empty_notes_message,
        github_url,
        close_label,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdatePrimaryAction {
    RestartToUpdate { disabled: bool },
    DownloadAndInstall,
    CancelDownload,
    Installing,
    None,
}

impl UpdatePrimaryAction {
    pub fn label(&self) -> Option<&'static str> {
        match self {
            Self::RestartToUpdate { .. } => Some("Restart to update"),
            Self::DownloadAndInstall => Some("Download & install"),
            Self::CancelDownload => Some("Cancel"),
            Self::Installing => Some("Installing…"),
            Self::None => Option::None,
        }
    }
}

pub fn resolve_update_primary_action(
    status: &AppUpdateStatus,
    active_ops: usize,
) -> UpdatePrimaryAction {
    match status {
        AppUpdateStatus::Ready(_) => UpdatePrimaryAction::RestartToUpdate {
            disabled: active_ops > 0,
        },
        AppUpdateStatus::Available(info)
        | AppUpdateStatus::Failed {
            retryable_info: Some(info),
            ..
        } if info.has_update && !info.exe_url.is_empty() && !info.sha256_url.is_empty() => {
            UpdatePrimaryAction::DownloadAndInstall
        }
        AppUpdateStatus::Downloading { .. } => UpdatePrimaryAction::CancelDownload,
        AppUpdateStatus::Installing => UpdatePrimaryAction::Installing,
        AppUpdateStatus::Idle
        | AppUpdateStatus::Checking
        | AppUpdateStatus::UpToDate { .. }
        | AppUpdateStatus::Available(_)
        | AppUpdateStatus::Failed { .. } => UpdatePrimaryAction::None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct UpdateDialogDetails {
    raw_version: String,
    notes: String,
    published_at: Option<String>,
    release_url: String,
}

fn extract_update_dialog_details(status: &AppUpdateStatus) -> Option<UpdateDialogDetails> {
    match status {
        AppUpdateStatus::Available(info)
        | AppUpdateStatus::Downloading { info, .. }
        | AppUpdateStatus::Failed {
            retryable_info: Some(info),
            ..
        } => Some(UpdateDialogDetails {
            raw_version: info.latest_version.clone(),
            notes: info.notes.clone(),
            published_at: (!info.published_at.trim().is_empty()).then(|| info.published_at.clone()),
            release_url: info.release_url.clone(),
        }),
        AppUpdateStatus::Ready(pending) => Some(UpdateDialogDetails {
            raw_version: pending.version.clone(),
            notes: pending.notes.clone(),
            published_at: pending.published_at.clone(),
            release_url: pending.release_url.clone(),
        }),
        AppUpdateStatus::Idle
        | AppUpdateStatus::Checking
        | AppUpdateStatus::UpToDate { .. }
        | AppUpdateStatus::Installing
        | AppUpdateStatus::Failed {
            retryable_info: None,
            ..
        } => None,
    }
}

fn resolve_update_dialog_details(
    status: &AppUpdateStatus,
    last_known: &mut Option<UpdateDialogDetails>,
) -> UpdateDialogDetails {
    if let Some(fresh) = extract_update_dialog_details(status) {
        *last_known = Some(fresh.clone());
        return fresh;
    }
    if matches!(status, AppUpdateStatus::Installing)
        && let Some(cached) = last_known.clone()
    {
        return cached;
    }
    UpdateDialogDetails::default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateDialogInitialFocus {
    Primary,
    Close,
    Later,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateDialogEnterBehavior {
    Ignore,
    Close,
    Download,
    RestartToUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct UpdateDialogFocusPolicy {
    initial_focus: UpdateDialogInitialFocus,
    enter: UpdateDialogEnterBehavior,
}

fn resolve_update_dialog_policy(
    is_whats_new: bool,
    primary: UpdatePrimaryAction,
) -> UpdateDialogFocusPolicy {
    if is_whats_new {
        return UpdateDialogFocusPolicy {
            initial_focus: UpdateDialogInitialFocus::Close,
            enter: UpdateDialogEnterBehavior::Close,
        };
    }
    match primary {
        UpdatePrimaryAction::None => UpdateDialogFocusPolicy {
            initial_focus: UpdateDialogInitialFocus::Close,
            enter: UpdateDialogEnterBehavior::Close,
        },
        UpdatePrimaryAction::DownloadAndInstall => UpdateDialogFocusPolicy {
            initial_focus: UpdateDialogInitialFocus::Primary,
            enter: UpdateDialogEnterBehavior::Download,
        },
        UpdatePrimaryAction::RestartToUpdate { disabled: false } => UpdateDialogFocusPolicy {
            initial_focus: UpdateDialogInitialFocus::Primary,
            enter: UpdateDialogEnterBehavior::RestartToUpdate,
        },
        UpdatePrimaryAction::RestartToUpdate { disabled: true }
        | UpdatePrimaryAction::CancelDownload
        | UpdatePrimaryAction::Installing => UpdateDialogFocusPolicy {
            initial_focus: UpdateDialogInitialFocus::Later,
            enter: UpdateDialogEnterBehavior::Ignore,
        },
    }
}

/// Whether Escape and backdrop clicks may dismiss the update dialog in its current state.
pub fn is_update_dialog_closable(mode: &UpdateDialogMode, status: &AppUpdateStatus) -> bool {
    match mode {
        UpdateDialogMode::WhatsNew { .. } => true,
        UpdateDialogMode::Update => !matches!(
            status,
            AppUpdateStatus::Downloading { .. } | AppUpdateStatus::Installing
        ),
    }
}

/// Synchronize the window's overlay update dialog with `AppModel::update_dialog`.
pub fn sync_update_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) {
    let (has_dialog, active_id) = {
        let win = window_entity.read(cx);
        (
            win.app.read(cx).update_dialog.is_some(),
            win.update_dialog_id,
        )
    };

    if has_dialog && active_id.is_none() {
        let id = open_update_dialog(window_entity.clone(), window, cx);
        let initial_focus = window_entity.read(cx).update_dialog_initial_focus.clone();
        window_entity.update(cx, |this, _| {
            this.update_dialog_id = Some(id);
        });
        let win_entity = window_entity.clone();
        window.defer(cx, move |window, cx| {
            let still_open = {
                let win = win_entity.read(cx);
                win.update_dialog_id == Some(id) && win.app.read(cx).update_dialog.is_some()
            };
            if still_open {
                initial_focus.focus(window, cx);
            }
        });
    } else if !has_dialog && let Some(id) = active_id {
        window_entity.update(cx, |this, _| {
            this.update_dialog_id = None;
        });
        window.close_dialog_by_id(id, cx);
        let fallback = window_entity.read(cx).focus_handle.clone();
        controls::ensure_focus_after_dialog_close(&fallback, window, cx);
    }
}

fn open_update_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let opened_id_slot: Rc<Cell<Option<DialogId>>> = Rc::new(Cell::new(None));
    let on_close_slot = Rc::clone(&opened_id_slot);
    let render_id_slot = Rc::clone(&opened_id_slot);
    let (initial_mode, initial_details) = {
        let app = window_entity.read(cx).app.read(cx);
        (
            app.update_dialog.clone(),
            extract_update_dialog_details(&app.app_update_status),
        )
    };
    let snapshot: Rc<RefCell<Option<UpdateDialogMode>>> = Rc::new(RefCell::new(initial_mode));
    let snapshot_for_render = Rc::clone(&snapshot);
    let last_details: Rc<RefCell<Option<UpdateDialogDetails>>> =
        Rc::new(RefCell::new(initial_details));
    let last_details_for_render = Rc::clone(&last_details);
    let close_entity = window_entity.clone();
    let render_entity = window_entity;

    let id = window.open_dialog(cx, move |dialog, _window, cx| {
        let p = theme::shell_palette(cx);

        let (active_id, live_mode, status, active_ops, initial_focus) = {
            let win = render_entity.read(cx);
            let app = win.app.read(cx);
            (
                win.update_dialog_id,
                app.update_dialog.clone(),
                app.app_update_status.clone(),
                win.ops.read(cx).active_summary().0,
                win.update_dialog_initial_focus.clone(),
            )
        };
        let expected_id = render_id_slot.get();
        let mode = if expected_id.is_some()
            && active_id == expected_id
            && let Some(live) = live_mode
        {
            *snapshot_for_render.borrow_mut() = Some(live.clone());
            Some(live)
        } else {
            snapshot_for_render.borrow().clone()
        };

        let closable = mode
            .as_ref()
            .is_none_or(|m| is_update_dialog_closable(m, &status));
        let on_close_entity = close_entity.clone();
        let on_close_id = Rc::clone(&on_close_slot);

        let base = controls::dialog_surface(dialog, controls::DIALOG_WIDTH_WIDE, closable, &p)
            .on_close(move |_, _, cx| {
                let expected_id = on_close_id.get();
                on_close_entity.update(cx, |this, cx| {
                    if expected_id.is_some() && this.update_dialog_id != expected_id {
                        return;
                    }
                    let installing = {
                        let app = this.app.read(cx);
                        matches!(app.update_dialog, Some(UpdateDialogMode::Update))
                            && matches!(app.app_update_status, AppUpdateStatus::Installing)
                    };
                    if installing {
                        return;
                    }
                    this.update_dialog_id = None;
                    this.app.update(cx, |app, cx| {
                        if app.update_dialog.is_some() {
                            app.update_dialog = None;
                            cx.notify();
                        }
                    });
                });
            });

        let Some(mode) = mode else {
            return base;
        };

        let details =
            resolve_update_dialog_details(&status, &mut last_details_for_render.borrow_mut());

        render_update_dialog(
            base,
            UpdateDialogState {
                mode,
                status,
                details,
                active_ops,
            },
            initial_focus,
            render_entity.clone(),
            cx,
        )
    });

    opened_id_slot.set(Some(id));
    id
}

fn format_release_date(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let date = trimmed
        .split_once('T')
        .map_or(trimmed, |(date_part, _)| date_part);
    (!date.is_empty()).then(|| date.to_string())
}

fn format_change_count(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 change".to_string()),
        n => Some(format!("{n} changes")),
    }
}

fn render_header(
    title: String,
    subtitle: Option<String>,
    p: &ShellPalette,
) -> impl IntoElement + use<> {
    h_flex()
        .items_center()
        .gap(px(12.0))
        .child(
            img(APP_ICON_ASSET_PATH)
                .size(px(36.0))
                .flex_shrink_0()
                .object_fit(ObjectFit::Contain),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(controls::dialog_title(title, p).font_features(theme::tabular()))
                .when_some(subtitle, |this, sub| {
                    this.child(
                        div()
                            .text_size(px(12.0))
                            .font_features(theme::tabular())
                            .text_color(p.muted)
                            .child(sub),
                    )
                }),
        )
}

struct UpdateDialogState {
    mode: UpdateDialogMode,
    status: AppUpdateStatus,
    details: UpdateDialogDetails,
    active_ops: usize,
}

fn render_update_dialog(
    dialog: Dialog,
    state: UpdateDialogState,
    initial_focus: FocusHandle,
    window_entity: Entity<RainstallerWindow>,
    cx: &mut App,
) -> Dialog {
    let UpdateDialogState {
        mode,
        status,
        details,
        active_ops,
    } = state;
    let p = theme::shell_palette(cx);
    let mono_family = cx.theme().mono_font_family.clone();

    match mode {
        UpdateDialogMode::WhatsNew {
            applied,
            just_updated,
        } => {
            let pres = resolve_whats_new_presentation(&applied.version, just_updated);
            let parsed = release_notes::parse_release_notes(&applied.notes);
            let mut subtitle_parts = Vec::new();
            if let Some(date) = format_release_date(applied.published_at.as_deref()) {
                subtitle_parts.push(format!("Released {date}"));
            }
            if let Some(changes) = format_change_count(parsed.change_count()) {
                subtitle_parts.push(changes);
            }
            let subtitle = (!subtitle_parts.is_empty()).then(|| subtitle_parts.join(" · "));
            let close_entity = window_entity;

            let notes_content = if parsed.is_empty() {
                div()
                    .text_size(px(13.0))
                    .text_color(p.muted)
                    .child(pres.empty_notes_message)
                    .into_any_element()
            } else {
                release_notes::render_release_notes(&parsed, "whats-new-dlg", &p)
            };

            let mut footer = controls::dialog_footer(&p);
            if let Some(url) = pres.github_url {
                footer = footer.child(
                    h_flex().mr_auto().items_center().child(
                        controls::button(
                            "whats-new-github",
                            "GitHub",
                            Some(IconName::ExternalLink),
                            Tone::Ghost,
                            false,
                            false,
                            &p,
                        )
                        .on_click(move |_, _, cx| {
                            cx.open_url(&url);
                        }),
                    ),
                );
            }
            let policy = resolve_update_dialog_policy(true, UpdatePrimaryAction::None);
            footer = footer.child(
                controls::button(
                    "whats-new-got-it",
                    pres.close_label,
                    None,
                    Tone::Accent,
                    false,
                    false,
                    &p,
                )
                .min_w(px(controls::DIALOG_ACTION_MIN_W))
                .when(
                    policy.initial_focus == UpdateDialogInitialFocus::Close,
                    |b| b.track_focus(&initial_focus),
                )
                .on_click(move |_, _, cx| {
                    close_entity.update(cx, |this, cx| {
                        this.close_update_dialog(cx);
                    });
                }),
            );

            dialog
                .on_ok(move |_, _, _| policy.enter == UpdateDialogEnterBehavior::Close)
                .child(
                    controls::dialog_body()
                        .gap(px(14.0))
                        .child(render_header(pres.title, subtitle, &p))
                        .child(
                            div()
                                .id("whats-new-dlg-notes")
                                .max_h(px(340.0))
                                .overflow_y_scrollbar()
                                .pt(px(12.0))
                                .border_t_1()
                                .border_color(p.stroke)
                                .child(notes_content),
                        ),
                )
                .footer(footer)
        }
        UpdateDialogMode::Update => {
            let ver = normalize_version_tag(&details.raw_version).to_string();
            let title = if ver.is_empty() {
                "Rainstaller update".to_string()
            } else {
                format!("Rainstaller v{ver}")
            };
            let parsed = release_notes::parse_release_notes(&details.notes);
            let subtitle = if ver.is_empty() {
                None
            } else {
                let current = normalize_version_tag(APP_VERSION);
                let mut parts = vec![format!("v{current} → v{ver}")];
                if let Some(date) = format_release_date(details.published_at.as_deref()) {
                    parts.push(format!("Released {date}"));
                }
                if let Some(changes) = format_change_count(parsed.change_count()) {
                    parts.push(changes);
                }
                Some(parts.join(" · "))
            };

            let primary = resolve_update_primary_action(&status, active_ops);
            let policy = resolve_update_dialog_policy(false, primary);
            let is_installing = matches!(status, AppUpdateStatus::Installing);

            let mut body = v_flex().gap(px(12.0));

            match &status {
                AppUpdateStatus::Ready(pending) => {
                    body = body.child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(theme::RADIUS_CARD)
                            .bg(p.layer)
                            .border_1()
                            .border_color(p.stroke)
                            .child(
                                Icon::new(IconName::ShieldCheck)
                                    .size(px(14.0))
                                    .text_color(p.success),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_features(theme::tabular())
                                    .text_color(p.ink)
                                    .child(format!(
                                        "SHA-256 verified · {}",
                                        format_bytes(pending.size_bytes)
                                    )),
                            ),
                    );
                }
                AppUpdateStatus::Downloading {
                    downloaded, total, ..
                } => {
                    let known_total = total.filter(|t| *t > 0);
                    let pct = known_total
                        .map(|t| ((*downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0) as f32)
                        .unwrap_or(0.0);
                    let label = match known_total {
                        Some(t) => format!(
                            "{}% · {} / {}",
                            pct.round() as u32,
                            format_bytes(*downloaded),
                            format_bytes(t)
                        ),
                        None => format_bytes(*downloaded),
                    };
                    body = body.child(
                        v_flex()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(theme::RADIUS_CARD)
                            .bg(p.layer)
                            .border_1()
                            .border_color(p.stroke)
                            .child(
                                Progress::new("upd-dlg-progress")
                                    .with_size(Size::XSmall)
                                    .color(p.accent)
                                    .value(pct)
                                    .loading(known_total.is_none()),
                            )
                            .child(
                                div()
                                    .font_family(mono_family)
                                    .font_features(theme::tabular())
                                    .text_size(px(11.0))
                                    .text_color(p.accent)
                                    .child(label),
                            ),
                    );
                }
                AppUpdateStatus::Failed { message, .. } => {
                    body = body.child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(theme::RADIUS_CARD)
                            .bg(p.banner_danger_bg)
                            .border_1()
                            .border_color(p.banner_danger_border)
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(14.0))
                                    .flex_shrink_0()
                                    .text_color(p.banner_danger_fg),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.0))
                                    .text_color(p.banner_danger_fg)
                                    .child(message.clone()),
                            ),
                    );
                }
                AppUpdateStatus::Installing => {
                    body = body.child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(theme::RADIUS_CARD)
                            .bg(p.layer)
                            .border_1()
                            .border_color(p.stroke)
                            .child(controls::spinner("upd-dlg-inst-spin", 12.0, p.accent))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.muted)
                                    .child("Preparing verified update and restarting…"),
                            ),
                    );
                }
                _ => {}
            }

            if matches!(
                primary,
                UpdatePrimaryAction::RestartToUpdate { disabled: true }
            ) {
                body = body.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(theme::RADIUS_CARD)
                        .bg(p.banner_warning_bg)
                        .border_1()
                        .border_color(p.banner_warning_border)
                        .child(
                            Icon::new(IconName::Info)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(p.banner_warning_fg),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(p.banner_warning_fg)
                                .child(BUSY_MOD_OPS_HINT),
                        ),
                );
            }

            body = body.child(
                div()
                    .id("upd-dlg-notes")
                    .max_h(px(340.0))
                    .overflow_y_scrollbar()
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(p.stroke)
                    .child(release_notes::render_release_notes(&parsed, "upd-dlg", &p)),
            );

            let https_release_url = {
                let trimmed = details.release_url.trim();
                release_notes::is_safe_release_note_url(trimmed).then(|| trimmed.to_string())
            };
            let show_dismiss = !ver.is_empty() && !is_installing;

            let mut footer = controls::dialog_footer(&p);
            if show_dismiss || https_release_url.is_some() {
                let mut left_group = h_flex().mr_auto().gap(px(6.0)).items_center();
                if show_dismiss {
                    let dismiss_entity = window_entity.clone();
                    let dismiss_ver = ver.clone();
                    left_group = left_group.child(
                        controls::button(
                            "upd-dlg-dismiss",
                            "Dismiss",
                            None,
                            Tone::Ghost,
                            false,
                            false,
                            &p,
                        )
                        .on_click(move |_, _, cx| {
                            let v = dismiss_ver.clone();
                            dismiss_entity.update(cx, |this, cx| {
                                this.dismiss_update_version(v, cx);
                            });
                        }),
                    );
                }
                if let Some(url) = https_release_url {
                    left_group = left_group.child(
                        controls::button(
                            "upd-dlg-github",
                            "GitHub",
                            Some(IconName::ExternalLink),
                            Tone::Ghost,
                            false,
                            false,
                            &p,
                        )
                        .on_click(move |_, _, cx| {
                            cx.open_url(&url);
                        }),
                    );
                }
                footer = footer.child(left_group);
            }

            let later_entity = window_entity.clone();
            let ok_entity = window_entity.clone();
            match primary {
                UpdatePrimaryAction::None => {
                    footer = footer.child(
                        controls::button(
                            "upd-dlg-close",
                            "Close",
                            None,
                            Tone::Accent,
                            false,
                            false,
                            &p,
                        )
                        .min_w(px(controls::DIALOG_ACTION_MIN_W))
                        .when(
                            policy.initial_focus == UpdateDialogInitialFocus::Close,
                            |b| b.track_focus(&initial_focus),
                        )
                        .on_click(move |_, _, cx| {
                            later_entity.update(cx, |this, cx| {
                                this.close_update_dialog(cx);
                            });
                        }),
                    );
                }
                action => {
                    let action_entity = window_entity;
                    let label = action.label().unwrap_or_default();
                    let track_primary = policy.initial_focus == UpdateDialogInitialFocus::Primary;
                    let primary_btn = match action {
                        UpdatePrimaryAction::RestartToUpdate { disabled } => {
                            let btn = controls::button(
                                "upd-dlg-primary",
                                label,
                                Some(IconName::RotateCcw),
                                Tone::Accent,
                                false,
                                disabled,
                                &p,
                            )
                            .min_w(px(controls::DIALOG_ACTION_MIN_W))
                            .when(track_primary, |b| b.track_focus(&initial_focus))
                            .on_click(move |_, _, cx| {
                                action_entity.update(cx, |this, cx| {
                                    this.install_pending_update(cx);
                                });
                            });
                            if disabled {
                                btn.tooltip(|window, cx| {
                                    controls::tooltip(BUSY_MOD_OPS_HINT, window, cx)
                                })
                            } else {
                                btn
                            }
                        }
                        UpdatePrimaryAction::DownloadAndInstall => controls::button(
                            "upd-dlg-primary",
                            label,
                            Some(IconName::Download),
                            Tone::Accent,
                            false,
                            false,
                            &p,
                        )
                        .min_w(px(controls::DIALOG_ACTION_MIN_W))
                        .when(track_primary, |b| b.track_focus(&initial_focus))
                        .on_click(move |_, _, cx| {
                            action_entity.update(cx, |this, cx| {
                                this.download_app_update(cx);
                            });
                        }),
                        UpdatePrimaryAction::CancelDownload => controls::button(
                            "upd-dlg-primary",
                            label,
                            None,
                            Tone::Danger,
                            false,
                            false,
                            &p,
                        )
                        .min_w(px(controls::DIALOG_ACTION_MIN_W))
                        .on_click(move |_, _, cx| {
                            action_entity.update(cx, |this, cx| {
                                this.cancel_app_update(cx);
                            });
                        }),
                        UpdatePrimaryAction::Installing => controls::button(
                            "upd-dlg-primary",
                            label,
                            None,
                            Tone::Accent,
                            true,
                            false,
                            &p,
                        )
                        .min_w(px(controls::DIALOG_ACTION_MIN_W)),
                        UpdatePrimaryAction::None => unreachable!(),
                    };
                    footer = footer.child(primary_btn).child(
                        controls::button(
                            "upd-dlg-later",
                            "Later",
                            None,
                            Tone::Plain,
                            false,
                            is_installing,
                            &p,
                        )
                        .min_w(px(controls::DIALOG_ACTION_MIN_W))
                        .when(
                            policy.initial_focus == UpdateDialogInitialFocus::Later
                                && !is_installing,
                            |b| b.track_focus(&initial_focus),
                        )
                        .on_click(move |_, _, cx| {
                            later_entity.update(cx, |this, cx| {
                                this.close_update_dialog(cx);
                            });
                        }),
                    );
                }
            }

            dialog
                .on_ok(move |_, _, cx| match policy.enter {
                    UpdateDialogEnterBehavior::Close => true,
                    UpdateDialogEnterBehavior::Download => {
                        ok_entity.update(cx, |this, cx| {
                            this.download_app_update(cx);
                        });
                        false
                    }
                    UpdateDialogEnterBehavior::RestartToUpdate => {
                        ok_entity.update(cx, |this, cx| {
                            this.install_pending_update(cx);
                        });
                        false
                    }
                    UpdateDialogEnterBehavior::Ignore => false,
                })
                .child(
                    controls::dialog_body()
                        .gap(px(14.0))
                        .child(render_header(title, subtitle, &p))
                        .child(body),
                )
                .footer(footer)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainstaller_core::{AppUpdateStatus, PendingUpdate, UpdateInfo};

    fn sample_info(ver: &str) -> UpdateInfo {
        UpdateInfo {
            current_version: "0.1.4".into(),
            latest_version: ver.into(),
            has_update: true,
            release_url: format!("https://github.com/renreirin/Rainstaller/releases/tag/{ver}"),
            notes: "### Features\n- **Fast**: Faster updates.".into(),
            exe_url: "https://example.invalid/Rainstaller.exe".into(),
            sha256_url: "https://example.invalid/Rainstaller.exe.sha256".into(),
            published_at: "2026-12-29T00:00:00Z".into(),
        }
    }

    fn sample_pending(ver: &str) -> PendingUpdate {
        PendingUpdate {
            version: ver.into(),
            sha256: "a".repeat(64),
            size_bytes: 12_345_678,
            exe_filename: format!("Rainstaller-{ver}.exe"),
            notes: "### Features\n- **Fast**: Faster updates.".into(),
            published_at: Some("2026-12-29T00:00:00Z".into()),
            release_url: format!("https://github.com/renreirin/Rainstaller/releases/tag/{ver}"),
        }
    }

    #[test]
    fn update_primary_action_label_tracks_available_downloading_ready_and_busy_mod_ops() {
        let info = sample_info("0.1.5");
        let pending = sample_pending("0.1.5");

        let avail = resolve_update_primary_action(&AppUpdateStatus::Available(info.clone()), 0);
        assert_eq!(avail, UpdatePrimaryAction::DownloadAndInstall);
        assert_eq!(avail.label(), Some("Download & install"));

        let retry = resolve_update_primary_action(
            &AppUpdateStatus::Failed {
                message: "network error".into(),
                retryable_info: Some(info.clone()),
            },
            0,
        );
        assert_eq!(retry, UpdatePrimaryAction::DownloadAndInstall);
        assert_eq!(retry.label(), Some("Download & install"));

        let non_retry = resolve_update_primary_action(
            &AppUpdateStatus::Failed {
                message: "rate limited".into(),
                retryable_info: None,
            },
            0,
        );
        assert_eq!(non_retry, UpdatePrimaryAction::None);
        assert_eq!(non_retry.label(), None);

        let dl = resolve_update_primary_action(
            &AppUpdateStatus::Downloading {
                info,
                downloaded: 500,
                total: Some(1000),
            },
            0,
        );
        assert_eq!(dl, UpdatePrimaryAction::CancelDownload);
        assert_eq!(dl.label(), Some("Cancel"));

        let ready_idle = resolve_update_primary_action(&AppUpdateStatus::Ready(pending.clone()), 0);
        assert_eq!(
            ready_idle,
            UpdatePrimaryAction::RestartToUpdate { disabled: false }
        );
        assert_eq!(ready_idle.label(), Some("Restart to update"));

        let ready_busy = resolve_update_primary_action(&AppUpdateStatus::Ready(pending), 2);
        assert_eq!(
            ready_busy,
            UpdatePrimaryAction::RestartToUpdate { disabled: true }
        );
        assert_eq!(ready_busy.label(), Some("Restart to update"));

        let installing = resolve_update_primary_action(&AppUpdateStatus::Installing, 0);
        assert_eq!(installing, UpdatePrimaryAction::Installing);
        assert_eq!(installing.label(), Some("Installing…"));

        for inactive in [
            AppUpdateStatus::Idle,
            AppUpdateStatus::Checking,
            AppUpdateStatus::UpToDate { checked_at: None },
        ] {
            let act = resolve_update_primary_action(&inactive, 0);
            assert_eq!(act, UpdatePrimaryAction::None);
            assert_eq!(act.label(), None);
        }

        // Available / retryable Failed without has_update or asset URLs must not offer Download & install.
        for incomplete in [
            UpdateInfo {
                has_update: false,
                ..sample_info("0.1.5")
            },
            UpdateInfo {
                exe_url: String::new(),
                ..sample_info("0.1.5")
            },
            UpdateInfo {
                sha256_url: String::new(),
                ..sample_info("0.1.5")
            },
        ] {
            assert_eq!(
                resolve_update_primary_action(&AppUpdateStatus::Available(incomplete.clone()), 0),
                UpdatePrimaryAction::None
            );
            assert_eq!(
                resolve_update_primary_action(
                    &AppUpdateStatus::Failed {
                        message: "err".into(),
                        retryable_info: Some(incomplete),
                    },
                    0,
                ),
                UpdatePrimaryAction::None
            );
        }
    }

    #[test]
    fn resolve_update_dialog_details_preserves_snapshot_during_installing() {
        let pending = sample_pending("0.1.5");
        let mut last_known = None;

        let ready_details = resolve_update_dialog_details(
            &AppUpdateStatus::Ready(pending.clone()),
            &mut last_known,
        );
        assert_eq!(ready_details.raw_version, "0.1.5");
        assert_eq!(ready_details.notes, pending.notes);
        assert_eq!(ready_details.published_at, pending.published_at);
        assert_eq!(ready_details.release_url, pending.release_url);

        // Transitioning Ready -> Installing keeps the last-known metadata instead of blanking.
        let installing_details =
            resolve_update_dialog_details(&AppUpdateStatus::Installing, &mut last_known);
        assert_eq!(installing_details, ready_details);
    }

    #[test]
    fn update_dialog_closable_blocks_downloading_and_installing_only() {
        let info = sample_info("0.2.0");
        let pending = sample_pending("0.2.0");
        let whats_new = UpdateDialogMode::WhatsNew {
            applied: rainstaller_core::AppliedUpdate {
                version: "0.2.0".into(),
                notes: String::new(),
                published_at: None,
            },
            just_updated: true,
        };

        assert!(is_update_dialog_closable(
            &UpdateDialogMode::Update,
            &AppUpdateStatus::Available(info.clone())
        ));
        assert!(is_update_dialog_closable(
            &UpdateDialogMode::Update,
            &AppUpdateStatus::Ready(pending)
        ));
        assert!(!is_update_dialog_closable(
            &UpdateDialogMode::Update,
            &AppUpdateStatus::Downloading {
                info,
                downloaded: 1024,
                total: Some(4096),
            }
        ));
        assert!(!is_update_dialog_closable(
            &UpdateDialogMode::Update,
            &AppUpdateStatus::Installing
        ));
        assert!(is_update_dialog_closable(
            &whats_new,
            &AppUpdateStatus::Installing
        ));
    }

    #[test]
    fn whats_new_presentation_handles_post_update_and_manual_click_modes() {
        let post = resolve_whats_new_presentation("v0.1.4", true);
        assert_eq!(post.title, "Updated to Rainstaller v0.1.4");
        assert_eq!(post.close_label, "Got it");
        assert_eq!(
            post.github_url.as_deref(),
            Some("https://github.com/renreirin/Rainstaller/releases/tag/v0.1.4")
        );

        let manual = resolve_whats_new_presentation("0.1.4", false);
        assert_eq!(manual.title, "Rainstaller v0.1.4");
        assert_eq!(manual.close_label, "Close");
        assert!(manual.empty_notes_message.contains("v0.1.4"));
        assert_eq!(
            manual.github_url.as_deref(),
            Some("https://github.com/renreirin/Rainstaller/releases/tag/v0.1.4")
        );

        let empty = resolve_whats_new_presentation("", false);
        assert_eq!(empty.title, "Rainstaller");
        assert_eq!(empty.github_url, None);
    }

    #[test]
    fn update_dialog_policy_covers_whats_new_and_all_primary_states() {
        assert_eq!(
            resolve_update_dialog_policy(true, UpdatePrimaryAction::None),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Close,
                enter: UpdateDialogEnterBehavior::Close,
            }
        );
        assert_eq!(
            resolve_update_dialog_policy(false, UpdatePrimaryAction::None),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Close,
                enter: UpdateDialogEnterBehavior::Close,
            }
        );
        assert_eq!(
            resolve_update_dialog_policy(false, UpdatePrimaryAction::DownloadAndInstall),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Primary,
                enter: UpdateDialogEnterBehavior::Download,
            }
        );
        assert_eq!(
            resolve_update_dialog_policy(
                false,
                UpdatePrimaryAction::RestartToUpdate { disabled: false },
            ),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Primary,
                enter: UpdateDialogEnterBehavior::RestartToUpdate,
            }
        );
        assert_eq!(
            resolve_update_dialog_policy(
                false,
                UpdatePrimaryAction::RestartToUpdate { disabled: true },
            ),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Later,
                enter: UpdateDialogEnterBehavior::Ignore,
            }
        );
        assert_eq!(
            resolve_update_dialog_policy(false, UpdatePrimaryAction::CancelDownload),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Later,
                enter: UpdateDialogEnterBehavior::Ignore,
            }
        );
        assert_eq!(
            resolve_update_dialog_policy(false, UpdatePrimaryAction::Installing),
            UpdateDialogFocusPolicy {
                initial_focus: UpdateDialogInitialFocus::Later,
                enter: UpdateDialogEnterBehavior::Ignore,
            }
        );
    }
}
