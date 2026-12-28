use std::path::Path;

use gpui_kit::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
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
use rainstaller_core::{APP_VERSION, CatalogSource, DEFAULT_CATALOG_URL};

use crate::{
    controls::{self, StateTone, Tone},
    mod_list, segmented,
    state::{AppModel, format_bytes, format_eta, format_speed, format_version},
    theme::{self, BackdropMode, ShellPalette, ThemePreference},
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
        .mt(px(if first { 6.0 } else { 24.0 }))
        .mb(px(6.0))
        .text_size(px(14.0))
        .font_weight(theme::LABEL_WEIGHT)
        .text_color(p.ink)
        .child(title)
}

/// Argus single setting card: bare 20px icon, title + description, trailing controls.
fn setting_card(
    icon: IconName,
    title: impl Into<SharedString>,
    desc: Option<AnyElement>,
    controls: Vec<AnyElement>,
    p: &ShellPalette,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(66.0))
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
                                .font_weight(theme::LABEL_WEIGHT)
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

pub fn render_settings(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    catalog_url_input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let input_url = catalog_url_input.read(cx).value().to_string();
    let (
        current_pref,
        requested,
        effective,
        animations_enabled,
        game_rows,
        game_count,
        mod_count,
        fetched_label,
        catalog_source,
        catalog_loading,
        catalog_error,
        offline_error,
        saved_url,
        app_update,
    ) = {
        let app = app_entity.read(cx);
        let games = app.games();
        let game_rows: Vec<_> = games
            .iter()
            .map(|g| (g.id.clone(), g.name.clone(), app.folder_info(&g.id)))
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
            .unwrap_or_else(|| app.catalog.as_ref().map_or(0, |c| c.mods.len()));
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
            game_rows,
            game_count,
            mod_count,
            fetched_label,
            app.catalog_source,
            app.catalog_loading,
            app.catalog_error.clone(),
            app.offline_error.clone(),
            app.config.catalog_url.clone(),
            app.app_update.clone(),
        )
    };

    let med = theme::transition_med();
    let has_update_info = app_update.info.as_ref().is_some_and(|i| i.has_update);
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
        if has_update_info { 1.0_f32 } else { 0.0_f32 },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let upd_prog_t = transition(
        ("settings-upd-prog", "fade"),
        if app_update.applying {
            1.0_f32
        } else {
            0.0_f32
        },
        med.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let upd_err_t = transition(
        ("settings-upd-err", "fade"),
        if app_update.error.is_some() {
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
    let os_reduced = theme::system_prefers_reduced_motion();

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
                    ["System", "Light", "Dark"],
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

    let folders_section = v_flex()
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
            this.children(game_rows.into_iter().map(|(game_id, game_name, folder)| {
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
                        false,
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
                            false,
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
                                    cx,
                                ))
                            })
                            .into_any_element(),
                    ),
                    controls,
                    &p,
                )
            }))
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
                                                .font_weight(theme::LABEL_WEIGHT)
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

    let check_update_view = view.clone();
    let apply_update_view = view.clone();
    let cancel_update_view = view.clone();
    let update_info = app_update.info.as_ref().filter(|i| i.has_update);
    let up_to_date =
        !app_update.checking && app_update.info.as_ref().is_some_and(|i| !i.has_update);
    let update_progress = app_update.progress.as_ref();
    let update_pct = update_progress
        .map(|prog| {
            if prog.percent.is_finite() {
                prog.percent.clamp(0.0, 100.0)
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    let update_status = match update_progress {
        Some(_) if update_pct >= 100.0 => "Verifying checksum & preparing restart…".to_string(),
        Some(prog) if prog.total_bytes > 0 => format!(
            "Downloading update… {}% · {} / {} · {} · {}",
            update_pct.round() as u32,
            format_bytes(prog.bytes_downloaded),
            format_bytes(prog.total_bytes),
            format_speed(prog.speed_bytes_per_sec),
            format_eta(prog.eta_seconds),
        ),
        Some(prog) => format!(
            "Downloading update… {} · {}",
            format_bytes(prog.bytes_downloaded),
            format_speed(prog.speed_bytes_per_sec),
        ),
        None => "Preparing download…".to_string(),
    };
    let update_notes_preview = update_info.and_then(|info| {
        let trimmed = info.notes.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut chars = trimmed.chars();
        let preview: String = chars.by_ref().take(600).collect();
        if chars.next().is_some() {
            Some(format!("{preview}…"))
        } else {
            Some(preview)
        }
    });

    let about_state_pill = if app_update.checking {
        Some(controls::state_pill(
            "about-upd-spin",
            "Checking…",
            StateTone::Busy,
            &p,
        ))
    } else if up_to_date {
        Some(controls::state_pill(
            "about-upd-ok",
            "Up to date",
            StateTone::Ok,
            &p,
        ))
    } else if update_info.is_some() {
        Some(controls::state_pill(
            "about-upd-avail",
            "Update available",
            StateTone::Warn,
            &p,
        ))
    } else {
        None
    };

    let about_section = v_flex()
        .gap(px(CARD_GAP))
        .child(
            v_flex()
                .rounded(theme::RADIUS_CARD)
                .bg(p.layer)
                .border_1()
                .border_color(p.stroke)
                .overflow_hidden()
                .child(
                    h_flex()
                        .px(px(16.0))
                        .py(px(14.0))
                        .gap(px(16.0))
                        .justify_between()
                        .items_center()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(180.0))
                                .gap(px(16.0))
                                .items_center()
                                .child(
                                    img(crate::APP_ICON_ASSET_PATH)
                                        .size(px(32.0))
                                        .flex_shrink_0()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .child(
                                    v_flex()
                                        .min_w_0()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .font_family(mono_family.clone())
                                                .text_size(px(13.0))
                                                .font_weight(theme::LABEL_WEIGHT)
                                                .text_color(p.ink)
                                                .child(format!("Rainstaller v{APP_VERSION}")),
                                        )
                                        .child(
                                            div().text_size(px(12.0)).text_color(p.muted).child(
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
                        .pl(px(64.0))
                        .pr(px(16.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(p.stroke)
                        .justify_between()
                        .items_center()
                        .gap(px(12.0))
                        .flex_wrap()
                        .child(
                            div().text_size(px(12.0)).text_color(p.muted).child(
                                if let Some(info) = update_info {
                                    format!("Latest release: {}", format_version(&info.latest_version))
                                } else {
                                    "Checks GitHub Releases with SHA-256 verification.".to_string()
                                },
                            ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .when(app_update.applying, |this| {
                                    let cancel_view = cancel_update_view.clone();
                                    this.child(
                                        controls::button(
                                            "cancel-app-update",
                                            "Cancel",
                                            None,
                                            Tone::Ghost,
                                            false,
                                            false,
                                            &p,
                                        )
                                        .on_click(move |_, _, cx| {
                                            cancel_view.update(cx, |this, cx| {
                                                this.cancel_app_update(cx);
                                            });
                                        }),
                                    )
                                })
                                .when(update_info.is_some(), |this| {
                                    this.child(
                                        controls::button(
                                            "apply-app-update",
                                            if app_update.applying {
                                                "Updating…"
                                            } else {
                                                "Download & install"
                                            },
                                            Some(IconName::Download),
                                            Tone::Accent,
                                            app_update.applying,
                                            false,
                                            &p,
                                        )
                                        .on_click(move |_, _, cx| {
                                            apply_update_view.update(cx, |this, cx| {
                                                this.apply_app_update(cx);
                                            });
                                        }),
                                    )
                                })
                                .child(
                                    controls::button(
                                        "check-for-updates",
                                        if app_update.checking {
                                            "Checking…"
                                        } else {
                                            "Check for updates"
                                        },
                                        Some(IconName::RefreshCw),
                                        Tone::Plain,
                                        app_update.checking,
                                        app_update.applying,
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
                .when_some(update_info, |this, _| {
                    this.when(
                        update_notes_preview.is_some() || app_update.applying,
                        |this| {
                            this.child(
                                v_flex()
                                    .px(px(16.0))
                                    .py(px(12.0))
                                    .gap(px(10.0))
                                    .border_t_1()
                                    .border_color(p.stroke)
                                    .opacity(upd_avail_t)
                                    .when_some(update_notes_preview.clone(), |this, notes| {
                                        this.child(
                                            div()
                                                .id("app-update-notes")
                                                .max_h(px(120.0))
                                                .overflow_y_scrollbar()
                                                .text_size(px(12.0))
                                                .text_color(p.muted)
                                                .child(notes),
                                        )
                                    })
                                    .when(app_update.applying, |this| {
                                        this.child(
                                            v_flex()
                                                .gap(px(6.0))
                                                .opacity(upd_prog_t)
                                                .child(
                                                    Progress::new("app-update-progress")
                                                        .with_size(Size::XSmall)
                                                        .color(p.accent)
                                                        .value(update_pct as f32)
                                                        .loading(update_progress.is_none()),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(mono_family.clone())
                                                        .font_features(theme::tabular())
                                                        .text_size(px(11.0))
                                                        .text_color(p.accent)
                                                        .child(update_status.clone()),
                                                ),
                                        )
                                    }),
                            )
                        },
                    )
                })
                .when_some(app_update.error.as_deref(), |this, err| {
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
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child("Keyboard shortcuts"),
                        ),
                )
                .child(
                    v_flex()
                        .gap(px(8.0))
                        .pl(px(36.0))
                        .child(shortcut_row("Home", &["Ctrl+0"], &p))
                        .child(shortcut_row("Switch game", &["Ctrl+1–9"], &p))
                        .child(shortcut_row("Search mods", &["/", "Ctrl+F"], &p))
                        .child(shortcut_row("Launch active game", &["F5"], &p))
                        .child(shortcut_row("Navigate mod list", &["↑ / ↓"], &p))
                        .child(shortcut_row("Toggle or install focused mod", &["Space"], &p))
                        .child(shortcut_row("Inspect focused mod", &["Enter"], &p))
                        .child(shortcut_row("Refresh catalog", &["Ctrl+R"], &p))
                        .child(shortcut_row("Toggle sidebar", &["Ctrl+B"], &p))
                        .child(shortcut_row("Open settings", &["Ctrl+,"], &p))
                        .child(shortcut_row(
                            "Dismiss dialog, inspector, or settings",
                            &["Esc"],
                            &p,
                        )),
                ),
        );

    div()
        .id("settings-scroll")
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
                                .text_size(px(24.0))
                                .font_weight(theme::LABEL_WEIGHT)
                                .text_color(p.ink)
                                .child("Settings"),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(p.muted)
                                .child("Configure appearance, game folders, and catalog source."),
                        ),
                )
                .child(section_heading("Appearance", true, &p))
                .child(appearance_section)
                .child(section_heading("Game Folders", false, &p))
                .child(folders_section)
                .child(section_heading("Catalog Source", false, &p))
                .child(catalog_card)
                .child(section_heading("About", false, &p))
                .child(about_section),
        )
}

fn shortcut_row(desc: &'static str, keys: &[&'static str], p: &ShellPalette) -> impl IntoElement {
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(div().text_size(px(13.0)).text_color(p.ink).child(desc))
        .child(
            h_flex()
                .gap(px(4.0))
                .items_center()
                .children(keys.iter().enumerate().flat_map(|(ix, key)| {
                    let sep = (ix > 0).then(|| {
                        div()
                            .text_size(px(11.0))
                            .text_color(p.faint)
                            .child("or")
                            .into_any_element()
                    });
                    sep.into_iter()
                        .chain(std::iter::once(controls::keycap(key, p).into_any_element()))
                })),
        )
}
