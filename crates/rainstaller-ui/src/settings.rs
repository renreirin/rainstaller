use std::path::Path;

use gpui_kit::{
    AnyElement, App, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window,
    assets::IconName,
    base::motion::transition,
    component::{
        ActiveTheme as _, Icon, Sizable as _, Size, h_flex, input::Input, input::InputState,
        progress::Progress, scroll::ScrollableElement as _, v_flex,
    },
    div, img,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::{APP_VERSION, AppUpdateStatus, CatalogSource, DEFAULT_CATALOG_URL};

use crate::{
    controls::{self, StateTone, Tone},
    mod_list, motion, release_notes, segmented,
    state::{AppModel, OpsModel, UpdateDialogMode, format_bytes, normalize_version_tag},
    theme::{self, BackdropMode, ShellPalette, ThemePreference},
    update_dialog::{self, UpdatePrimaryAction},
    window::RainstallerWindow,
};

const CARD_GAP: f32 = 4.0;

fn format_fetched_at(raw: Option<&str>) -> String {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "Never".to_string();
    };
    if let Some((date, time_part)) = raw.split_once('T') {
        let hhmm: String = time_part.chars().take(5).collect();
        if hhmm.len() == 5 {
            return format!("{date} {hhmm} UTC");
        }
    }
    raw.to_string()
}

fn section_heading(title: &'static str, first: bool, p: &ShellPalette) -> impl IntoElement {
    div()
        .mt(px(if first { 6.0 } else { 28.0 }))
        .mb(px(6.0))
        .text_size(px(14.0))
        .font_weight(theme::LABEL_WEIGHT)
        .text_color(p.ink)
        .child(title)
}

/// Single setting card: 68px total height (42px row + 12px vertical padding + 2px border).
fn setting_card(
    icon: IconName,
    title: impl Into<SharedString>,
    desc: Option<AnyElement>,
    controls: Vec<AnyElement>,
    p: &ShellPalette,
) -> AnyElement {
    h_flex()
        .w_full()
        .px(px(16.0))
        .py(px(12.0))
        .gap(px(16.0))
        .items_center()
        .justify_between()
        .flex_wrap()
        .rounded(theme::RADIUS_CARD)
        .bg(p.layer)
        .border_1()
        .border_color(p.stroke)
        .child(
            h_flex()
                .flex_1()
                .min_w(px(180.0))
                .min_h(px(42.0))
                .gap(px(16.0))
                .items_center()
                .child(
                    div()
                        .w(px(20.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon).size(px(20.0)).text_color(p.ink)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(p.ink)
                                .child(title.into()),
                        )
                        .when_some(desc, |d, el| d.child(el)),
                ),
        )
        .when(!controls.is_empty(), |this| {
            this.child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .children(controls),
            )
        })
        .into_any_element()
}

fn toggle_row(
    icon: IconName,
    title: &'static str,
    desc: &'static str,
    toggle: AnyElement,
    divider: bool,
    p: &ShellPalette,
) -> AnyElement {
    h_flex()
        .w_full()
        .px(px(16.0))
        .py(px(12.0))
        .gap(px(16.0))
        .items_center()
        .justify_between()
        .flex_wrap()
        .when(divider, |this| this.border_t_1().border_color(p.stroke))
        .child(
            h_flex()
                .flex_1()
                .min_w(px(180.0))
                .min_h(px(42.0))
                .gap(px(16.0))
                .items_center()
                .child(
                    div()
                        .w(px(20.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon).size(px(20.0)).text_color(p.ink)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(p.ink)
                                .child(title),
                        )
                        .child(div().text_size(px(12.0)).text_color(p.muted).child(desc)),
                ),
        )
        .child(toggle)
        .into_any_element()
}

pub(crate) fn keyboard_shortcut_rows() -> &'static [(&'static str, &'static str)] {
    &[
        ("Home", "Ctrl+0"),
        ("Switch game", "Ctrl+1–9"),
        ("Cycle focus between panes", "F6 / Shift+F6"),
        ("Search mods", "/ or Ctrl+F"),
        ("Paste co-op loadout", "Ctrl+V"),
        ("Launch active game", "F5"),
        ("Navigate mod list", "↑ / ↓"),
        ("Jump to first / last mod", "Home / End"),
        ("Page through mod list", "PgUp / PgDn"),
        ("Toggle or install focused mod", "Space"),
        ("Inspect focused mod", "Enter"),
        ("Open context menu", "Shift+F10 / Menu"),
        ("Refresh catalog", "Ctrl+R"),
        ("Toggle sidebar", "Ctrl+B"),
        ("Open settings", "Ctrl+,"),
        ("Dismiss dialog, inspector, or settings", "Esc"),
    ]
}

pub fn render_settings(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    catalog_url_input: &Entity<InputState>,
    pane_focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let input_url = catalog_url_input.read(cx).value().to_string();
    let active_ops = ops_entity.read(cx).active_summary().0;
    let (
        current_pref,
        requested,
        effective,
        animations_enabled,
        os_reduced,
        auto_check_updates,
        auto_download_updates,
        show_whats_new,
        game_rows,
        game_count,
        mod_count,
        fetched_label,
        catalog_source,
        catalog_loading,
        catalog_error,
        offline_error,
        saved_url,
        app_update_status,
    ) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let games = app.games();
        let game_rows: Vec<_> = games
            .iter()
            .map(|g| {
                (
                    g.id.clone(),
                    g.name.clone(),
                    app.folder_info(&g.id),
                    ops.is_game_locked(&g.id),
                )
            })
            .collect();
        let game_count = app
            .catalog_meta
            .as_ref()
            .map(|m| m.game_count)
            .unwrap_or_else(|| games.len());
        let mod_count = app
            .catalog_meta
            .as_ref()
            .map(|m| m.mod_count)
            .unwrap_or_else(|| app.catalog().map_or(0, |c| c.mods.len()));
        let fetched_label = format_fetched_at(
            app.catalog_meta
                .as_ref()
                .and_then(|m| m.fetched_at.as_deref()),
        );
        (
            app.theme_pref,
            app.requested_backdrop,
            app.effective_backdrop,
            app.animations_enabled,
            app.system_prefers_reduced_motion,
            app.config.auto_check_updates,
            app.config.auto_download_updates,
            app.config.show_whats_new,
            game_rows,
            game_count,
            mod_count,
            fetched_label,
            app.catalog_source,
            app.catalog_loading,
            app.catalog_error.clone(),
            app.offline_error.clone(),
            app.config.catalog_url.clone(),
            app.app_update_status.clone(),
        )
    };

    let med = motion::transition_med();
    let has_update_details = match &app_update_status {
        AppUpdateStatus::Available(info) => info.has_update,
        AppUpdateStatus::Downloading { .. }
        | AppUpdateStatus::Ready(_)
        | AppUpdateStatus::Failed {
            retryable_info: Some(_),
            ..
        } => true,
        AppUpdateStatus::Idle
        | AppUpdateStatus::Checking
        | AppUpdateStatus::UpToDate { .. }
        | AppUpdateStatus::Installing
        | AppUpdateStatus::Failed {
            retryable_info: None,
            ..
        } => false,
    };
    let is_downloading = matches!(app_update_status, AppUpdateStatus::Downloading { .. });
    let is_checking = matches!(app_update_status, AppUpdateStatus::Checking);
    let is_installing = matches!(app_update_status, AppUpdateStatus::Installing);
    let update_error_msg = match &app_update_status {
        AppUpdateStatus::Failed { message, .. } => Some(message.clone()),
        _ => None,
    };

    let cat_err_t = transition(
        ("settings-cat-err", "fade"),
        if catalog_error.is_some() {
            1.0_f32
        } else {
            0.0_f32
        },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let offline_t = transition(
        ("settings-offline", "fade"),
        if offline_error.is_some() {
            1.0_f32
        } else {
            0.0_f32
        },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let upd_avail_t = transition(
        ("settings-upd-avail", "fade"),
        if has_update_details { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let upd_prog_t = transition(
        ("settings-upd-prog", "fade"),
        if is_downloading { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let upd_err_t = transition(
        ("settings-upd-err", "fade"),
        if update_error_msg.is_some() {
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

    let game_noun = if game_count == 1 { "game" } else { "games" };
    let mod_noun = if mod_count == 1 { "mod" } else { "mods" };
    let counts_label = format!("{game_count} {game_noun} · {mod_count} {mod_noun}");

    let (source_label, source_tone) = match catalog_source {
        CatalogSource::Remote => ("Remote", StateTone::Ok),
        CatalogSource::Cache => ("Offline copy", StateTone::Warn),
        CatalogSource::None => ("Unavailable", StateTone::Neutral),
    };
    let is_default_url =
        input_url.trim() == DEFAULT_CATALOG_URL && saved_url == DEFAULT_CATALOG_URL;

    let theme_index = match current_pref {
        ThemePreference::System => 0,
        ThemePreference::Light => 1,
        ThemePreference::Dark => 2,
    };
    let backdrop_index = match requested {
        BackdropMode::Mica => 0,
        BackdropMode::MicaAlt => 1,
        BackdropMode::Solid => 2,
    };

    let theme_view = view.clone();
    let backdrop_view = view.clone();
    let anim_view = view.clone();
    let save_view = view.clone();
    let reset_url_view = view.clone();
    let refresh_view = view.clone();

    let appearance_section = v_flex()
        .gap(px(CARD_GAP))
        .child(setting_card(
            IconName::SunMoon,
            "Theme",
            Some(
                div()
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child("Match Windows or choose a fixed mode")
                    .into_any_element(),
            ),
            vec![
                segmented::segmented_switcher(
                    "settings-theme",
                    [
                        ThemePreference::System.label(),
                        ThemePreference::Light.label(),
                        ThemePreference::Dark.label(),
                    ],
                    theme_index,
                    move |ix, window, cx| {
                        let pref = match ix {
                            1 => ThemePreference::Light,
                            2 => ThemePreference::Dark,
                            _ => ThemePreference::System,
                        };
                        theme_view.update(cx, |this, cx| {
                            this.set_theme_preference(pref, window, cx);
                        });
                    },
                    window,
                    cx,
                )
                .into_any_element(),
            ],
            &p,
        ))
        .child(setting_card(
            IconName::Layers,
            "Window backdrop",
            Some(
                v_flex()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.muted)
                            .child("Windows 11 translucent surface material"),
                    )
                    .when(effective != requested, |this| {
                        this.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.warning)
                                .child(format!("Using {} (fallback)", effective.label())),
                        )
                    })
                    .into_any_element(),
            ),
            vec![
                segmented::segmented_switcher(
                    "settings-backdrop",
                    ["Mica", "Mica Alt", "Solid"],
                    backdrop_index,
                    move |ix, window, cx| {
                        let mode = match ix {
                            1 => BackdropMode::MicaAlt,
                            2 => BackdropMode::Solid,
                            _ => BackdropMode::Mica,
                        };
                        backdrop_view.update(cx, |this, cx| {
                            this.set_backdrop_mode(mode, window, cx);
                        });
                    },
                    window,
                    cx,
                )
                .into_any_element(),
            ],
            &p,
        ))
        .child(setting_card(
            IconName::Sparkles,
            "Animations",
            Some(
                v_flex()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.muted)
                            .child("Smooth transitions for navigation, toggles, and panels"),
                    )
                    .when(os_reduced, |this| {
                        this.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.warning)
                                .child("Paused while Windows animation effects are off"),
                        )
                    })
                    .into_any_element(),
            ),
            vec![controls::toggle(
                "settings-animations",
                "Toggle animations",
                animations_enabled,
                false,
                move |enabled, _, cx| {
                    anim_view.update(cx, |this, cx| {
                        this.set_animations_enabled(enabled, cx);
                    });
                },
                window,
                cx,
            )],
            &p,
        ));

    let folders_section =
        v_flex()
            .gap(px(CARD_GAP))
            .when(game_rows.is_empty(), |this| {
                this.child(setting_card(
                    IconName::FolderOpen,
                    "No games configured",
                    Some(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.muted)
                            .child("Load a catalog to configure game folders.")
                            .into_any_element(),
                    ),
                    Vec::new(),
                    &p,
                ))
            })
            .when(!game_rows.is_empty(), |this| {
                this.children(game_rows.into_iter().map(
                    |(game_id, game_name, folder, game_locked)| {
                        let active_path = folder.active_path().map(Path::to_path_buf);
                        let is_override = folder.is_override();
                        let is_verified = active_path.is_some() && folder.is_verified();

                        let (tile_icon, status_label, status_tone) = if active_path.is_none() {
                            (IconName::FolderOpen, "Not found", StateTone::Neutral)
                        } else if is_verified {
                            (IconName::FolderCheck, "Verified", StateTone::Ok)
                        } else {
                            (IconName::FolderOpen, "Unverified", StateTone::Warn)
                        };

                        let path_text = active_path
                            .as_deref()
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Not detected".to_string());

                        let browse_view = view.clone();
                        let browse_gid = game_id.clone();
                        let open_view = view.clone();
                        let open_path = active_path.clone();
                        let reset_view = view.clone();
                        let reset_gid = game_id.clone();

                        let mut controls: Vec<AnyElement> = vec![
                            controls::state_pill(
                                SharedString::from(format!("settings-folder-state-{game_id}")),
                                status_label,
                                status_tone,
                                &p,
                            ),
                            controls::button(
                                SharedString::from(format!("settings-browse-{game_id}")),
                                "Browse…",
                                Some(IconName::FolderOpen),
                                Tone::Plain,
                                false,
                                game_locked,
                                &p,
                            )
                            .on_click(move |_, window, cx| {
                                let gid = browse_gid.clone();
                                browse_view.update(cx, |this, cx| {
                                    this.pick_game_folder(gid, window, cx);
                                });
                            })
                            .into_any_element(),
                            controls::button(
                                SharedString::from(format!("settings-open-{game_id}")),
                                "Open",
                                Some(IconName::ExternalLink),
                                Tone::Plain,
                                false,
                                open_path.is_none(),
                                &p,
                            )
                            .on_click(move |_, _, cx| {
                                if let Some(path) = open_path.clone() {
                                    open_view.update(cx, |this, cx| {
                                        this.open_folder(path, cx);
                                    });
                                }
                            })
                            .into_any_element(),
                        ];
                        if is_override {
                            controls.push(
                                controls::button(
                                    SharedString::from(format!("settings-reset-folder-{game_id}")),
                                    "Reset",
                                    Some(IconName::RotateCcw),
                                    Tone::Ghost,
                                    false,
                                    game_locked,
                                    &p,
                                )
                                .on_click(move |_, _, cx| {
                                    let gid = reset_gid.clone();
                                    reset_view.update(cx, |this, cx| {
                                        this.reset_game_folder(gid, cx);
                                    });
                                })
                                .into_any_element(),
                            );
                        }

                        setting_card(
                            tile_icon,
                            game_name,
                            Some(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_family.clone())
                                            .text_size(px(12.0))
                                            .text_color(p.muted)
                                            .child(path_text),
                                    )
                                    .when(is_override, |d| {
                                        d.child(mod_list::pill(
                                            "Override",
                                            p.badge_neutral_bg,
                                            p.badge_neutral_fg,
                                        ))
                                    })
                                    .into_any_element(),
                            ),
                            controls,
                            &p,
                        )
                    },
                ))
            });

    let catalog_card = v_flex()
        .rounded(theme::RADIUS_CARD)
        .bg(p.layer)
        .border_1()
        .border_color(p.stroke)
        .overflow_hidden()
        .child(
            v_flex()
                .px(px(16.0))
                .py(px(14.0))
                .gap(px(12.0))
                .child(
                    h_flex()
                        .gap(px(16.0))
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(180.0))
                                .gap(px(16.0))
                                .items_center()
                                .child(
                                    div()
                                        .w(px(20.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(IconName::Globe)
                                                .size(px(20.0))
                                                .text_color(p.ink),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::NORMAL)
                                                .text_color(p.ink)
                                                .child("Catalog URL"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(p.muted)
                                                .child("Remote HTTPS mod catalog endpoint"),
                                        ),
                                ),
                        )
                        .child(controls::state_pill(
                            "settings-cat-source",
                            source_label,
                            source_tone,
                            &p,
                        )),
                )
                .child(
                    h_flex()
                        .pl(px(36.0))
                        .gap(px(8.0))
                        .items_center()
                        .child(div().flex_1().min_w_0().child(controls::text_field(
                            catalog_url_input,
                            Input::new(catalog_url_input),
                            !catalog_loading,
                            window,
                            cx,
                        )))
                        .child(
                            controls::button(
                                "save-catalog-url",
                                "Save & refresh",
                                None,
                                Tone::Plain,
                                catalog_loading,
                                false,
                                &p,
                            )
                            .on_click(move |_, _, cx| {
                                save_view.update(cx, |this, cx| {
                                    let url = this.catalog_url_input.read(cx).value().to_string();
                                    this.save_catalog_url(url, cx);
                                });
                            }),
                        ),
                ),
        )
        .child(
            h_flex()
                .min_h(px(52.0))
                .pl(px(52.0))
                .pr(px(16.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(p.stroke)
                .justify_between()
                .items_center()
                .gap(px(12.0))
                .flex_wrap()
                .child(
                    h_flex()
                        .gap(px(10.0))
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .font_family(mono_family.clone())
                                .font_features(theme::tabular())
                                .text_size(px(12.0))
                                .text_color(p.muted)
                                .child(counts_label),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.faint)
                                .child(format!("Fetched {fetched_label}")),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(
                            controls::button(
                                "reset-catalog-url",
                                "Reset default",
                                Some(IconName::RotateCcw),
                                Tone::Ghost,
                                false,
                                catalog_loading || is_default_url,
                                &p,
                            )
                            .on_click(move |_, window, cx| {
                                reset_url_view.update(cx, |this, cx| {
                                    this.catalog_url_input.update(cx, |input, cx| {
                                        input.set_value(DEFAULT_CATALOG_URL, window, cx);
                                    });
                                    this.save_catalog_url(DEFAULT_CATALOG_URL.to_string(), cx);
                                });
                            }),
                        )
                        .child(
                            controls::button(
                                "settings-refresh-catalog",
                                "Refresh",
                                Some(IconName::RefreshCw),
                                Tone::Plain,
                                catalog_loading,
                                false,
                                &p,
                            )
                            .on_click(move |_, _, cx| {
                                refresh_view.update(cx, |this, cx| {
                                    this.refresh_catalog(true, cx);
                                });
                            }),
                        ),
                ),
        )
        .when_some(catalog_error, |this, err| {
            let tip = format!("Catalog error: {err}");
            this.child(
                h_flex()
                    .id("settings-cat-err-banner")
                    .px(px(16.0))
                    .py(px(10.0))
                    .gap(px(8.0))
                    .items_center()
                    .border_t_1()
                    .border_color(p.stroke)
                    .bg(p.banner_danger_bg)
                    .opacity(cat_err_t)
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
                            .text_size(px(12.0))
                            .text_color(p.banner_danger_fg)
                            .child(format!("Catalog error: {err}")),
                    ),
            )
        })
        .when_some(offline_error, |this, err| {
            let tip = format!("Offline — showing saved catalog: {err}");
            this.child(
                h_flex()
                    .id("settings-offline-banner")
                    .px(px(16.0))
                    .py(px(10.0))
                    .gap(px(8.0))
                    .items_center()
                    .border_t_1()
                    .border_color(p.stroke)
                    .bg(p.banner_warning_bg)
                    .opacity(offline_t)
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
                            .text_size(px(12.0))
                            .text_color(p.banner_warning_fg)
                            .child(format!("Offline — showing saved catalog: {err}")),
                    ),
            )
        });

    let auto_check_view = view.clone();
    let auto_download_view = view.clone();
    let whats_new_view = view.clone();
    let updates_card = v_flex()
        .rounded(theme::RADIUS_CARD)
        .bg(p.layer)
        .border_1()
        .border_color(p.stroke)
        .overflow_hidden()
        .child(toggle_row(
            IconName::RefreshCw,
            "Check for updates on startup",
            "Automatically check GitHub Releases for newer Rainstaller versions",
            controls::toggle(
                "settings-auto-check-updates",
                "Toggle check for updates on startup",
                auto_check_updates,
                false,
                move |enabled, _, cx| {
                    auto_check_view.update(cx, |this, cx| {
                        this.set_auto_check_updates(enabled, cx);
                    });
                },
                window,
                cx,
            ),
            false,
            &p,
        ))
        .child(toggle_row(
            IconName::Download,
            "Download updates in the background",
            "Download and SHA-256 verify updates so they are ready on restart",
            controls::toggle(
                "settings-auto-download-updates",
                "Toggle download updates in the background",
                auto_download_updates,
                false,
                move |enabled, _, cx| {
                    auto_download_view.update(cx, |this, cx| {
                        this.set_auto_download_updates(enabled, cx);
                    });
                },
                window,
                cx,
            ),
            true,
            &p,
        ))
        .child(toggle_row(
            IconName::Sparkles,
            "Show What's New after updating",
            "Display release notes the first time Rainstaller opens after an update",
            controls::toggle(
                "settings-show-whats-new",
                "Toggle show What's New after updating",
                show_whats_new,
                false,
                move |enabled, _, cx| {
                    whats_new_view.update(cx, |this, cx| {
                        this.set_show_whats_new(enabled, cx);
                    });
                },
                window,
                cx,
            ),
            true,
            &p,
        ));

    let check_update_view = view.clone();
    let open_notes_view = view.clone();
    let primary_action_view = view.clone();
    let primary_action = if has_update_details || is_installing {
        update_dialog::resolve_update_primary_action(&app_update_status, active_ops)
    } else {
        UpdatePrimaryAction::None
    };

    let about_state_pill = match &app_update_status {
        AppUpdateStatus::Idle => None,
        AppUpdateStatus::Checking => Some(controls::state_pill(
            "about-upd-spin",
            "Checking…",
            StateTone::Busy,
            &p,
        )),
        AppUpdateStatus::UpToDate { .. } => Some(controls::state_pill(
            "about-upd-ok",
            "Up to date",
            StateTone::Ok,
            &p,
        )),
        AppUpdateStatus::Available(info) if info.has_update => Some(controls::state_pill(
            "about-upd-avail",
            "Update available",
            StateTone::Warn,
            &p,
        )),
        AppUpdateStatus::Available(_) => Some(controls::state_pill(
            "about-upd-ok",
            "Up to date",
            StateTone::Ok,
            &p,
        )),
        AppUpdateStatus::Downloading { .. } => Some(controls::state_pill(
            "about-upd-dl",
            "Downloading…",
            StateTone::Busy,
            &p,
        )),
        AppUpdateStatus::Ready(_) => Some(controls::state_pill(
            "about-upd-ready",
            "Update ready",
            StateTone::Ok,
            &p,
        )),
        AppUpdateStatus::Installing => Some(controls::state_pill(
            "about-upd-inst",
            "Installing…",
            StateTone::Busy,
            &p,
        )),
        AppUpdateStatus::Failed { .. } => Some(controls::state_pill(
            "about-upd-err",
            "Update failed",
            StateTone::Danger,
            &p,
        )),
    };

    let about_subtitle = match &app_update_status {
        AppUpdateStatus::Ready(pending) => format!(
            "Update ready: v{} · SHA-256 verified ({})",
            normalize_version_tag(&pending.version),
            format_bytes(pending.size_bytes),
        ),
        AppUpdateStatus::Available(info) if info.has_update => {
            format!(
                "Latest release: v{}",
                normalize_version_tag(&info.latest_version)
            )
        }
        AppUpdateStatus::Downloading { info, .. } => {
            format!(
                "Downloading v{}…",
                normalize_version_tag(&info.latest_version)
            )
        }
        AppUpdateStatus::Installing => "Preparing verified update and restarting…".to_string(),
        AppUpdateStatus::Failed {
            retryable_info: Some(info),
            ..
        } => format!(
            "Latest release: v{}",
            normalize_version_tag(&info.latest_version)
        ),
        _ => "Checks GitHub Releases with SHA-256 verification.".to_string(),
    };

    let update_notes_raw = match &app_update_status {
        AppUpdateStatus::Available(info) if info.has_update => Some(info.notes.as_str()),
        AppUpdateStatus::Downloading { info, .. } => Some(info.notes.as_str()),
        AppUpdateStatus::Ready(pending) => Some(pending.notes.as_str()),
        AppUpdateStatus::Failed {
            retryable_info: Some(info),
            ..
        } => Some(info.notes.as_str()),
        _ => None,
    };
    let parsed_update_notes = update_notes_raw
        .map(release_notes::parse_release_notes)
        .filter(|parsed| !parsed.is_empty());

    let download_progress_display = match &app_update_status {
        AppUpdateStatus::Downloading {
            downloaded, total, ..
        } => {
            let known_total = total.filter(|t| *t > 0);
            let pct = known_total
                .map(|t| ((*downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0) as f32)
                .unwrap_or(0.0);
            let status_text = match known_total {
                Some(t) => format!(
                    "Downloading update… {}% · {} / {}",
                    pct.round() as u32,
                    format_bytes(*downloaded),
                    format_bytes(t),
                ),
                None => format!("Downloading update… {}", format_bytes(*downloaded)),
            };
            Some((pct, known_total.is_none(), status_text))
        }
        _ => None,
    };

    let busy_restart_blocked = matches!(
        primary_action,
        UpdatePrimaryAction::RestartToUpdate { disabled: true }
    );
    let rendered_notes_preview = parsed_update_notes
        .as_ref()
        .map(|parsed| release_notes::render_release_notes(parsed, "settings-upd-notes", &p));

    let copy_diag_view = view.clone();
    let about_section = v_flex()
        .gap(px(CARD_GAP))
        .child(
            v_flex()
                .rounded(theme::RADIUS_SURFACE)
                .bg(p.layer)
                .border_1()
                .border_color(p.stroke)
                .overflow_hidden()
                .child(
                    h_flex()
                        .min_h(px(112.0))
                        .px(px(20.0))
                        .py(px(16.0))
                        .gap(px(20.0))
                        .justify_between()
                        .items_center()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(220.0))
                                .gap(px(20.0))
                                .items_center()
                                .child(
                                    img(crate::APP_ICON_ASSET_PATH)
                                        .size(px(44.0))
                                        .flex_shrink_0()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(4.0))
                                        .child(
                                            h_flex()
                                                .flex_wrap()
                                                .items_baseline()
                                                .gap_x(px(10.0))
                                                .child(
                                                    div()
                                                        .font_family(theme::DISPLAY_FONT)
                                                        .text_size(px(24.0))
                                                        .font_weight(theme::LABEL_WEIGHT)
                                                        .text_color(p.ink)
                                                        .child("Rainstaller"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(13.0))
                                                        .font_features(theme::tabular())
                                                        .text_color(p.muted)
                                                        .child(format!("v{APP_VERSION}")),
                                                ),
                                        )
                                        .child(
                                            div().text_size(px(13.0)).text_color(p.muted).child(
                                                "Installs mods directly into the game folder. Disabled mods and backups stay in <game>/.rainstaller/.",
                                            ),
                                        ),
                                ),
                        )
                        .when_some(about_state_pill, |this, pill| this.child(pill)),
                )
                .child(
                    h_flex()
                        .min_h(px(52.0))
                        .px(px(20.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(p.stroke)
                        .justify_between()
                        .items_center()
                        .gap(px(12.0))
                        .flex_wrap()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_features(theme::tabular())
                                .text_color(p.muted)
                                .child(about_subtitle),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .flex_wrap()
                                .when(has_update_details, |this| {
                                    let notes_view = open_notes_view.clone();
                                    this.child(
                                        controls::button(
                                            "view-update-release-notes",
                                            "View release notes",
                                            None,
                                            Tone::Ghost,
                                            false,
                                            false,
                                            &p,
                                        )
                                        .on_click(move |_, _, cx| {
                                            notes_view.update(cx, |this, cx| {
                                                this.open_update_dialog(
                                                    UpdateDialogMode::Update,
                                                    cx,
                                                );
                                            });
                                        }),
                                    )
                                })
                                .when_some(primary_action.label(), |this, label| {
                                    let view_for_action = primary_action_view.clone();
                                    let btn = match primary_action {
                                        UpdatePrimaryAction::RestartToUpdate { disabled } => {
                                            let btn = controls::button(
                                                "restart-app-update",
                                                label,
                                                Some(IconName::RotateCcw),
                                                Tone::Accent,
                                                false,
                                                disabled,
                                                &p,
                                            )
                                            .on_click(move |_, _, cx| {
                                                view_for_action.update(cx, |this, cx| {
                                                    this.install_pending_update(cx);
                                                });
                                            });
                                            if disabled {
                                                btn.tooltip(|window, cx| {
                                                    controls::tooltip(
                                                        "Finish active mod operations before restarting.",
                                                        window,
                                                        cx,
                                                    )
                                                })
                                            } else {
                                                btn
                                            }
                                        }
                                        UpdatePrimaryAction::DownloadAndInstall => {
                                            controls::button(
                                                "download-app-update",
                                                label,
                                                Some(IconName::Download),
                                                Tone::Accent,
                                                false,
                                                false,
                                                &p,
                                            )
                                            .on_click(move |_, _, cx| {
                                                view_for_action.update(cx, |this, cx| {
                                                    this.download_app_update(cx);
                                                });
                                            })
                                        }
                                        UpdatePrimaryAction::CancelDownload => controls::button(
                                            "cancel-app-update",
                                            label,
                                            None,
                                            Tone::Ghost,
                                            false,
                                            false,
                                            &p,
                                        )
                                        .on_click(move |_, _, cx| {
                                            view_for_action.update(cx, |this, cx| {
                                                this.cancel_app_update(cx);
                                            });
                                        }),
                                        UpdatePrimaryAction::Installing => controls::button(
                                            "installing-app-update",
                                            label,
                                            None,
                                            Tone::Accent,
                                            true,
                                            false,
                                            &p,
                                        ),
                                        UpdatePrimaryAction::None => unreachable!(),
                                    };
                                    this.child(btn)
                                })
                                .child(
                                    controls::button(
                                        "check-for-updates",
                                        if is_checking {
                                            "Checking…"
                                        } else {
                                            "Check for updates"
                                        },
                                        Some(IconName::RefreshCw),
                                        Tone::Plain,
                                        is_checking,
                                        is_downloading || is_installing,
                                        &p,
                                    )
                                    .on_click(move |_, _, cx| {
                                        check_update_view.update(cx, |this, cx| {
                                            this.check_for_update(cx);
                                        });
                                    }),
                                ),
                        ),
                )
                .when(
                    rendered_notes_preview.is_some()
                        || download_progress_display.is_some()
                        || busy_restart_blocked,
                    |this| {
                        this.child(
                            v_flex()
                                .px(px(16.0))
                                .py(px(12.0))
                                .gap(px(10.0))
                                .border_t_1()
                                .border_color(p.stroke)
                                .opacity(upd_avail_t)
                                .when_some(download_progress_display, |this, (pct, loading, status)| {
                                    this.child(
                                        v_flex()
                                            .gap(px(6.0))
                                            .opacity(upd_prog_t)
                                            .child(
                                                Progress::new("app-update-progress")
                                                    .with_size(Size::XSmall)
                                                    .color(p.accent)
                                                    .value(pct)
                                                    .loading(loading),
                                            )
                                            .child(
                                                div()
                                                    .font_family(mono_family.clone())
                                                    .font_features(theme::tabular())
                                                    .text_size(px(11.0))
                                                    .text_color(p.accent)
                                                    .child(status),
                                            ),
                                    )
                                })
                                .when(busy_restart_blocked, |this| {
                                    this.child(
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
                                                    .text_size(px(12.0))
                                                    .text_color(p.banner_warning_fg)
                                                    .child("Finish active mod operations before restarting."),
                                            ),
                                    )
                                })
                                .when_some(rendered_notes_preview, |this, notes_el| {
                                    this.child(
                                        div()
                                            .id("app-update-notes")
                                            .max_h(px(160.0))
                                            .overflow_y_scrollbar()
                                            .child(notes_el),
                                    )
                                }),
                        )
                    },
                )
                .when_some(update_error_msg, |this, err| {
                    let tip = format!("Update error: {err}");
                    this.child(
                        h_flex()
                            .id("settings-upd-err-banner")
                            .px(px(16.0))
                            .py(px(10.0))
                            .gap(px(8.0))
                            .items_center()
                            .border_t_1()
                            .border_color(p.stroke)
                            .bg(p.banner_danger_bg)
                            .opacity(upd_err_t)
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
                                    .text_size(px(12.0))
                                    .text_color(p.banner_danger_fg)
                                    .child(format!("Update error: {err}")),
                            ),
                    )
                }),
        )
        .child(setting_card(
            IconName::FileText,
            "Diagnostics",
            Some(
                div()
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child("Copy anonymized app, display, and library summary for bug reports. No file paths or URLs.")
                    .into_any_element(),
            ),
            vec![
                controls::button(
                    "copy-diagnostics",
                    "Copy diagnostics",
                    Some(IconName::Copy),
                    Tone::Plain,
                    false,
                    false,
                    &p,
                )
                .on_click(move |_, window, cx| {
                    copy_diag_view.update(cx, |this, cx| {
                        this.copy_diagnostics(window, cx);
                    });
                })
                .into_any_element(),
            ],
            &p,
        ))
        .child(
            v_flex()
                .px(px(16.0))
                .py(px(14.0))
                .gap(px(10.0))
                .rounded(theme::RADIUS_CARD)
                .bg(p.layer)
                .border_1()
                .border_color(p.stroke)
                .child(
                    h_flex()
                        .gap(px(16.0))
                        .items_center()
                        .child(
                            div()
                                .w(px(20.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(IconName::Keyboard).size(px(20.0)).text_color(p.ink),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(p.ink)
                                .child("Keyboard shortcuts"),
                        ),
                )
                .child(
                    v_flex().gap(px(8.0)).pl(px(36.0)).children(
                        keyboard_shortcut_rows()
                            .iter()
                            .map(|&(desc, keys)| shortcut_row(desc, keys, &p)),
                    ),
                ),
        );

    div()
        .id("settings-scroll")
        .track_focus(pane_focus)
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .max_w(px(860.0))
                .mx_auto()
                .px(px(24.0))
                .pt(px(16.0))
                .pb(px(36.0))
                .child(
                    v_flex()
                        .gap(px(4.0))
                        .mb(px(16.0))
                        .child(
                            div()
                                .font_family(theme::DISPLAY_FONT)
                                .text_size(px(26.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child("Settings"),
                        )
                        .child(div().text_size(px(13.0)).text_color(p.muted).child(
                            "Configure appearance, game folders, catalog source, and updates.",
                        )),
                )
                .child(section_heading("Appearance", true, &p))
                .child(appearance_section)
                .child(section_heading("Game Folders", false, &p))
                .child(folders_section)
                .child(section_heading("Catalog Source", false, &p))
                .child(catalog_card)
                .child(section_heading("Updates", false, &p))
                .child(updates_card)
                .child(section_heading("About", false, &p))
                .child(about_section),
        )
}

fn shortcut_row(desc: &'static str, keys: &'static str, p: &ShellPalette) -> impl IntoElement {
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(div().text_size(px(13.0)).text_color(p.ink).child(desc))
        .child(h_flex().gap(px(4.0)).items_center().children(
            keys.split(" or ").enumerate().flat_map(|(ix, key)| {
                let sep = (ix > 0).then(|| {
                    div()
                        .text_size(px(11.0))
                        .text_color(p.faint)
                        .child("or")
                        .into_any_element()
                });
                sep.into_iter()
                    .chain(std::iter::once(controls::keycap(key, p).into_any_element()))
            }),
        ))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::keyboard_shortcut_rows;

    #[test]
    fn keyboard_shortcut_rows_are_unique_non_empty_and_synced_with_shortcuts() {
        let rows = keyboard_shortcut_rows();
        assert!(!rows.is_empty());

        let mut labels = HashSet::new();
        let mut keys = HashSet::new();
        for &(label, key) in rows {
            assert!(!label.trim().is_empty(), "shortcut label must not be empty");
            assert!(!key.trim().is_empty(), "shortcut key must not be empty");
            assert!(
                labels.insert(label),
                "duplicate shortcut label `{label}` in settings card"
            );
            assert!(
                keys.insert(key),
                "duplicate shortcut key `{key}` in settings card"
            );
        }

        for expected_key in [
            "Ctrl+0",
            "Ctrl+1–9",
            "F6 / Shift+F6",
            "/ or Ctrl+F",
            "Ctrl+V",
            "F5",
            "↑ / ↓",
            "Home / End",
            "PgUp / PgDn",
            "Space",
            "Enter",
            "Shift+F10 / Menu",
            "Ctrl+R",
            "Ctrl+B",
            "Ctrl+,",
            "Esc",
        ] {
            assert!(
                rows.iter().any(|&(_, key)| key == expected_key),
                "expected shortcut `{expected_key}` in keyboard_shortcut_rows()"
            );
        }
    }
}
