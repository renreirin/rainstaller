//! Per-game launch options modal and first-run launch choice prompt.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui_kit::{
    App, Entity, Focusable as _, ParentElement as _, SharedString, Styled as _, Window,
    component::{
        ActiveTheme as _, WindowExt as _,
        dialog::{Dialog, DialogId},
        h_flex,
        input::{Input, InputState},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{LaunchMode, parse_launch_args};

use crate::{
    controls::{self, Tone},
    segmented,
    state::LaunchOptionsDialogState,
    theme::{self, ShellPalette},
    window::RainstallerWindow,
};

/// Returns the inline status hint shown under the mode selector when `Auto` is selected.
pub fn auto_mode_status_hint(has_steam_app_id: bool, steam_managed: Option<bool>) -> &'static str {
    if !has_steam_app_id {
        return "Direct launch (no Steam App ID)";
    }
    match steam_managed {
        Some(true) => "Auto (Steam detected)",
        Some(false) => "Auto (not in Steam library)",
        None => "Auto (checking Steam library…)",
    }
}

/// Returns `true` when custom Direct launch arguments will not be used by the active mode.
pub fn should_show_steam_args_note(
    mode: LaunchMode,
    has_steam_app_id: bool,
    steam_managed: Option<bool>,
) -> bool {
    if !has_steam_app_id {
        return false;
    }
    match mode {
        LaunchMode::Steam => true,
        LaunchMode::Auto => steam_managed == Some(true),
        LaunchMode::Direct => false,
    }
}

/// Validates custom Direct launch argument syntax via `rainstaller_core::parse_launch_args`.
pub fn validate_launch_args_input(raw: &str) -> Result<usize, String> {
    parse_launch_args(raw)
        .map(|tokens| tokens.len())
        .map_err(|err| err.to_string())
}

/// Reports whether the Launch Options dialog can currently commit changes.
pub fn can_save_launch_options(state: &LaunchOptionsDialogState) -> bool {
    !state.saving && validate_launch_args_input(&state.args_text).is_ok()
}

pub(crate) fn launch_mode_options(
    has_steam_app_id: bool,
    first_run_prompt: bool,
) -> &'static [LaunchMode] {
    match (has_steam_app_id, first_run_prompt) {
        (true, true) => &[LaunchMode::Direct, LaunchMode::Steam],
        (true, false) => &[LaunchMode::Auto, LaunchMode::Steam, LaunchMode::Direct],
        (false, true) => &[LaunchMode::Direct],
        (false, false) => &[LaunchMode::Auto, LaunchMode::Direct],
    }
}

pub(crate) fn normalize_launch_mode(mode: LaunchMode, has_steam_app_id: bool) -> LaunchMode {
    if !has_steam_app_id && mode == LaunchMode::Steam {
        LaunchMode::Direct
    } else {
        mode
    }
}

pub(crate) fn launch_mode_label(mode: LaunchMode) -> &'static str {
    match mode {
        LaunchMode::Auto => "Auto",
        LaunchMode::Steam => "Steam",
        LaunchMode::Direct => "Direct (.exe)",
    }
}

/// Synchronize the window's Launch Options overlay dialog with `AppModel::launch_options_dialog`.
pub fn sync_launch_options_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) {
    let (has_dialog, active_id, input) = {
        let win = window_entity.read(cx);
        (
            win.app.read(cx).launch_options_dialog.is_some(),
            win.launch_options_dialog_id,
            win.launch_args_input.clone(),
        )
    };

    if has_dialog && active_id.is_none() {
        let id = open_launch_options_dialog(window_entity.clone(), window, cx);
        window_entity.update(cx, |this, _| {
            this.launch_options_dialog_id = Some(id);
        });
        let win_entity = window_entity.clone();
        window.defer(cx, move |window, cx| {
            let still_open = {
                let win = win_entity.read(cx);
                win.launch_options_dialog_id == Some(id)
                    && win.app.read(cx).launch_options_dialog.is_some()
            };
            if still_open {
                input.focus_handle(cx).focus(window, cx);
            }
        });
    } else if !has_dialog && let Some(id) = active_id {
        window_entity.update(cx, |this, _| {
            this.launch_options_dialog_id = None;
        });
        window.close_dialog_by_id(id, cx);
        let fallback = window_entity.read(cx).focus_handle.clone();
        controls::ensure_focus_after_dialog_close(&fallback, window, cx);
    }
}

/// Open the Launch Options overlay dialog via `WindowExt::open_dialog`.
///
/// Never calls `cx.new(...)` inside the builder closure; owns `launch_args_input` on
/// `RainstallerWindow` and guards `on_close` and live reads with `Rc<Cell<Option<DialogId>>>`.
pub fn open_launch_options_dialog(
    window_entity: Entity<RainstallerWindow>,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let opened_id_slot: Rc<Cell<Option<DialogId>>> = Rc::new(Cell::new(None));
    let on_close_slot = Rc::clone(&opened_id_slot);
    let render_id_slot = Rc::clone(&opened_id_slot);
    let snapshot: Rc<RefCell<Option<LaunchOptionsDialogState>>> = Rc::new(RefCell::new(
        window_entity
            .read(cx)
            .app
            .read(cx)
            .launch_options_dialog
            .clone(),
    ));
    let snapshot_for_render = Rc::clone(&snapshot);
    let close_entity = window_entity.clone();
    let render_entity = window_entity;

    let id = window.open_dialog(cx, move |dialog, window, cx| {
        let p = theme::shell_palette(cx);
        let mono_family = cx.theme().mono_font_family.clone();

        let (active_id, live_state, launch_args_input) = {
            let win = render_entity.read(cx);
            (
                win.launch_options_dialog_id,
                win.app.read(cx).launch_options_dialog.clone(),
                win.launch_args_input.clone(),
            )
        };
        let expected_id = render_id_slot.get();
        let dlg_state = if expected_id.is_some()
            && active_id == expected_id
            && let Some(live) = live_state
        {
            *snapshot_for_render.borrow_mut() = Some(live.clone());
            Some(live)
        } else {
            snapshot_for_render.borrow().clone()
        };

        let saving = dlg_state.as_ref().is_some_and(|s| s.saving);
        let on_close_entity = close_entity.clone();
        let on_close_id = Rc::clone(&on_close_slot);

        let base = controls::dialog_surface(dialog, controls::DIALOG_WIDTH_CONFIRM, !saving, &p)
            .on_close(move |_, _, cx| {
                let expected_id = on_close_id.get();
                on_close_entity.update(cx, |this, cx| {
                    if expected_id.is_some() && this.launch_options_dialog_id != expected_id {
                        return;
                    }
                    if this
                        .app
                        .read(cx)
                        .launch_options_dialog
                        .as_ref()
                        .is_some_and(|d| d.saving)
                    {
                        return;
                    }
                    this.launch_options_dialog_id = None;
                    this.app.update(cx, |app, cx| {
                        if app.launch_options_dialog.take().is_some() {
                            cx.notify();
                        }
                    });
                });
            });

        let Some(dlg_state) = dlg_state else {
            return base;
        };

        render_launch_options_dialog(
            base,
            dlg_state,
            launch_args_input,
            render_entity.clone(),
            mono_family,
            &p,
            window,
            cx,
        )
    });

    opened_id_slot.set(Some(id));
    id
}

#[allow(clippy::too_many_arguments)]
fn render_launch_options_dialog(
    dialog: Dialog,
    dlg_state: LaunchOptionsDialogState,
    launch_args_input: Entity<InputState>,
    window_entity: Entity<RainstallerWindow>,
    mono_family: SharedString,
    p: &ShellPalette,
    window: &mut Window,
    cx: &mut App,
) -> Dialog {
    let p = *p;
    let saving = dlg_state.saving;
    let first_run = dlg_state.first_run_prompt;
    let can_save = can_save_launch_options(&dlg_state);
    let can_play = {
        let win = window_entity.read(cx);
        let app = win.app.read(cx);
        let ops = win.ops.read(cx);
        app.can_play_game(&dlg_state.game_id, ops)
    };
    let can_save_and_play = can_save && can_play;

    let options = launch_mode_options(dlg_state.has_steam_app_id, first_run);
    let effective_mode = if (first_run && dlg_state.mode == LaunchMode::Auto)
        || (!dlg_state.has_steam_app_id && dlg_state.mode == LaunchMode::Steam)
    {
        LaunchMode::Direct
    } else {
        dlg_state.mode
    };
    let selected_idx = options
        .iter()
        .position(|&m| m == effective_mode)
        .unwrap_or(0);
    let mode_labels: Vec<&'static str> = options.iter().map(|&m| launch_mode_label(m)).collect();
    let mode_entity = window_entity.clone();
    let has_steam = dlg_state.has_steam_app_id;

    let args_validation = validate_launch_args_input(&dlg_state.args_text);
    let show_steam_note = should_show_steam_args_note(
        effective_mode,
        dlg_state.has_steam_app_id,
        dlg_state.steam_managed,
    );

    let title = if first_run {
        format!("Choose how to launch {}", dlg_state.game_name)
    } else {
        format!("{} launch options", dlg_state.game_name)
    };

    let mut body = controls::dialog_body()
        .gap(px(14.0))
        .child(controls::dialog_title(title, &p));

    if first_run {
        body = body.child(
            div()
                .text_size(px(13.0))
                .text_color(p.muted)
                .child(
                    "This folder isn't in your Steam library. Choose Direct (.exe) to launch this install directly, or Steam to launch through Steam.",
                ),
        );
    }

    body = body.child(
        v_flex()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(p.ink)
                    .child("Launch mode"),
            )
            .child(h_flex().child(segmented::segmented_switcher(
                "launch-mode-seg",
                mode_labels,
                selected_idx,
                move |idx, _window, cx| {
                    let modes = launch_mode_options(has_steam, first_run);
                    if let Some(&chosen) = modes.get(idx) {
                        mode_entity.update(cx, |this, cx| {
                            this.set_launch_options_mode(chosen, cx);
                        });
                    }
                },
                window,
                cx,
            )))
            .when(effective_mode == LaunchMode::Auto, |this| {
                this.child(div().text_size(px(12.0)).text_color(p.muted).child(
                    auto_mode_status_hint(dlg_state.has_steam_app_id, dlg_state.steam_managed),
                ))
            }),
    );

    body = body.child(
        v_flex()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(theme::LABEL_WEIGHT)
                    .text_color(p.ink)
                    .child("Custom launch arguments (Direct)"),
            )
            .child(
                div()
                    .min_w_0()
                    .font_family(mono_family)
                    .child(controls::text_field(
                        &launch_args_input,
                        Input::new(&launch_args_input).disabled(saving),
                        !saving,
                        window,
                        cx,
                    )),
            )
            .when_some(args_validation.err(), |this, err| {
                this.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.danger)
                        .child(SharedString::from(err)),
                )
            })
            .when(show_steam_note, |this| {
                this.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.muted)
                        .child(
                            "Custom arguments apply only to Direct launches. Steam launches use arguments configured in Steam.",
                        ),
                )
            }),
    );

    let save_entity = window_entity.clone();
    let save_play_entity = window_entity.clone();
    let cancel_entity = window_entity.clone();
    let ok_entity = window_entity;

    let mut footer = controls::dialog_footer(&p);
    if first_run {
        footer = footer.child(
            controls::button(
                "dlg-launch-opts-save-play",
                "Save & Play",
                None,
                Tone::Accent,
                saving,
                !can_save_and_play,
                &p,
            )
            .min_w(px(controls::DIALOG_ACTION_MIN_W))
            .on_click(move |_, _, cx| {
                save_play_entity.update(cx, |this, cx| {
                    this.save_launch_options(true, cx);
                });
            }),
        );
    } else {
        footer = footer
            .child(
                controls::button(
                    "dlg-launch-opts-save",
                    "Save",
                    None,
                    Tone::Accent,
                    saving,
                    !can_save,
                    &p,
                )
                .min_w(px(controls::DIALOG_ACTION_MIN_W))
                .on_click(move |_, _, cx| {
                    save_entity.update(cx, |this, cx| {
                        this.save_launch_options(false, cx);
                    });
                }),
            )
            .child(
                controls::button(
                    "dlg-launch-opts-save-play",
                    "Save & Play",
                    None,
                    Tone::Plain,
                    false,
                    !can_save_and_play,
                    &p,
                )
                .min_w(px(controls::DIALOG_ACTION_MIN_W))
                .on_click(move |_, _, cx| {
                    save_play_entity.update(cx, |this, cx| {
                        this.save_launch_options(true, cx);
                    });
                }),
            );
    }

    footer = footer.child(
        controls::button(
            "dlg-launch-opts-cancel",
            "Cancel",
            None,
            Tone::Plain,
            false,
            saving,
            &p,
        )
        .min_w(px(controls::DIALOG_ACTION_MIN_W))
        .on_click(move |_, _, cx| {
            cancel_entity.update(cx, |this, cx| {
                this.dismiss_launch_options_dialog(cx);
            });
        }),
    );

    dialog
        .on_ok(move |_, _, cx| {
            let allow = if first_run {
                can_save_and_play
            } else {
                can_save
            };
            if allow {
                ok_entity.update(cx, |this, cx| {
                    this.save_launch_options(first_run, cx);
                });
            }
            false
        })
        .child(body)
        .footer(footer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_mode_status_hint_covers_all_detection_states() {
        assert_eq!(
            auto_mode_status_hint(false, None),
            "Direct launch (no Steam App ID)"
        );
        assert_eq!(
            auto_mode_status_hint(false, Some(true)),
            "Direct launch (no Steam App ID)"
        );
        assert_eq!(
            auto_mode_status_hint(true, Some(true)),
            "Auto (Steam detected)"
        );
        assert_eq!(
            auto_mode_status_hint(true, Some(false)),
            "Auto (not in Steam library)"
        );
        assert_eq!(
            auto_mode_status_hint(true, None),
            "Auto (checking Steam library…)"
        );
    }

    #[test]
    fn should_show_steam_args_note_matches_effective_steam_launch() {
        assert!(should_show_steam_args_note(LaunchMode::Steam, true, None));
        assert!(should_show_steam_args_note(
            LaunchMode::Steam,
            true,
            Some(false)
        ));
        assert!(should_show_steam_args_note(
            LaunchMode::Auto,
            true,
            Some(true)
        ));

        assert!(!should_show_steam_args_note(
            LaunchMode::Direct,
            true,
            Some(true)
        ));
        assert!(!should_show_steam_args_note(LaunchMode::Steam, false, None));
        assert!(!should_show_steam_args_note(
            LaunchMode::Auto,
            true,
            Some(false)
        ));
        assert!(!should_show_steam_args_note(LaunchMode::Auto, true, None));
        assert!(!should_show_steam_args_note(
            LaunchMode::Auto,
            false,
            Some(true)
        ));
    }

    #[test]
    fn validate_launch_args_input_reports_valid_and_invalid_quotes() {
        assert_eq!(validate_launch_args_input(""), Ok(0));
        assert_eq!(
            validate_launch_args_input(r#"--windowed "a b" -dir C:\Games\GTFO"#),
            Ok(4)
        );
        assert!(validate_launch_args_input("\"--unclosed").is_err());
        assert!(validate_launch_args_input("--arg\0bad").is_err());
    }

    #[test]
    fn can_save_launch_options_blocks_while_saving_or_invalid_args() {
        let mut state = LaunchOptionsDialogState {
            game_id: "gtfo".into(),
            game_name: "GTFO".into(),
            has_steam_app_id: true,
            steam_managed: Some(false),
            mode: LaunchMode::Direct,
            args_text: "--windowed".into(),
            first_run_prompt: false,
            saving: false,
            probe_seq: 1,
        };
        assert!(can_save_launch_options(&state));

        state.saving = true;
        assert!(!can_save_launch_options(&state));

        state.saving = false;
        state.args_text = "\"unclosed".into();
        assert!(!can_save_launch_options(&state));
    }

    #[test]
    fn launch_mode_options_omits_auto_on_first_run_prompt() {
        assert_eq!(
            launch_mode_options(true, true),
            &[LaunchMode::Direct, LaunchMode::Steam]
        );
        assert_eq!(launch_mode_options(false, true), &[LaunchMode::Direct]);
        assert_eq!(
            launch_mode_options(true, false),
            &[LaunchMode::Auto, LaunchMode::Steam, LaunchMode::Direct]
        );
        assert_eq!(
            launch_mode_options(false, false),
            &[LaunchMode::Auto, LaunchMode::Direct]
        );
    }

    #[test]
    fn normalize_launch_mode_and_labels_handle_missing_steam_app_id() {
        assert_eq!(
            normalize_launch_mode(LaunchMode::Steam, true),
            LaunchMode::Steam
        );
        assert_eq!(
            normalize_launch_mode(LaunchMode::Steam, false),
            LaunchMode::Direct
        );
        assert_eq!(
            normalize_launch_mode(LaunchMode::Auto, false),
            LaunchMode::Auto
        );
        assert_eq!(
            normalize_launch_mode(LaunchMode::Direct, false),
            LaunchMode::Direct
        );
        assert_eq!(launch_mode_label(LaunchMode::Auto), "Auto");
        assert_eq!(launch_mode_label(LaunchMode::Steam), "Steam");
        assert_eq!(launch_mode_label(LaunchMode::Direct), "Direct (.exe)");
    }
}
