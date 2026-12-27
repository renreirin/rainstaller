use std::path::Path;

use gpui_kit::{
    App, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window,
    assets::IconName,
    base::transition,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        progress::Progress,
        scroll::ScrollableElement as _,
        switch::Switch,
        tab::{Tab, TabBar},
        tooltip::Tooltip,
        v_flex,
    },
    div, img,
    prelude::FluentBuilder as _,
    px, rems,
};
use rainstaller_core::{APP_VERSION, CatalogSource, DEFAULT_CATALOG_URL};

use crate::{
    mod_list,
    state::{AppModel, format_bytes, format_eta, format_speed, format_version},
    theme::{self, BackdropMode, ThemePreference},
    window::RainstallerWindow,
};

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

fn section_heading(title: &'static str, fg: Hsla) -> impl IntoElement {
    div()
        .px_1()
        .mb_2p5()
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(title)
}

fn icon_tile(icon: IconName, icon_color: Hsla, bg: Hsla, border: Hsla) -> impl IntoElement {
    h_flex()
        .w(px(36.0))
        .h(px(36.0))
        .flex_shrink_0()
        .rounded(theme::RADIUS_PILL)
        .bg(bg)
        .border_1()
        .border_color(border)
        .items_center()
        .justify_center()
        .child(Icon::new(icon).size(px(18.0)).text_color(icon_color))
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

    let fast = theme::fast_transition(cx);
    let has_update_info = app_update.info.as_ref().is_some_and(|i| i.has_update);
    let cat_err_t = transition(
        ("settings-cat-err", "fade"),
        if catalog_error.is_some() {
            1.0_f32
        } else {
            0.0_f32
        },
        fast.clone(),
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
        fast.clone(),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let upd_avail_t = transition(
        ("settings-upd-avail", "fade"),
        if has_update_info { 1.0_f32 } else { 0.0_f32 },
        fast.clone(),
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
        fast.clone(),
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
        fast,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let palette = theme::shell_palette(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let success = palette.badge_success_fg;
    let warning = palette.badge_warning_fg;
    let mono_family = cx.theme().mono_font_family.clone();

    let game_noun = if game_count == 1 { "game" } else { "games" };
    let mod_noun = if mod_count == 1 { "mod" } else { "mods" };
    let counts_label = format!("{game_count} {game_noun} · {mod_count} {mod_noun}");

    let (source_label, source_bg, source_fg) = match catalog_source {
        CatalogSource::Remote => ("Remote", palette.badge_success_bg, palette.badge_success_fg),
        CatalogSource::Cache => (
            "Offline copy",
            palette.badge_warning_bg,
            palette.badge_warning_fg,
        ),
        CatalogSource::None => (
            "Unavailable",
            palette.badge_neutral_bg,
            palette.badge_neutral_fg,
        ),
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

    let appearance_card = v_flex()
        .rounded(theme::RADIUS_CARD)
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.card_border)
        .overflow_hidden()
        .child(
            h_flex()
                .px_5()
                .py_4()
                .justify_between()
                .items_center()
                .gap_4()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .child(icon_tile(
                            IconName::SunMoon,
                            muted_fg,
                            palette.surface_subtle,
                            palette.divider,
                        ))
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(rems(0.95))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child("Theme"),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.84))
                                        .text_color(muted_fg)
                                        .child("Match Windows or choose a fixed mode"),
                                ),
                        ),
                )
                .child(
                    TabBar::new("settings-theme")
                        .segmented()
                        .selected_index(theme_index)
                        .child(Tab::new().label("System"))
                        .child(Tab::new().label("Light"))
                        .child(Tab::new().label("Dark"))
                        .on_click(move |ix, window, cx| {
                            let pref = match *ix {
                                1 => ThemePreference::Light,
                                2 => ThemePreference::Dark,
                                _ => ThemePreference::System,
                            };
                            theme_view.update(cx, |this, cx| {
                                this.set_theme_preference(pref, window, cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex()
                .px_5()
                .py_4()
                .border_t_1()
                .border_color(palette.divider)
                .justify_between()
                .items_center()
                .gap_4()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .child(icon_tile(
                            IconName::Layers,
                            muted_fg,
                            palette.surface_subtle,
                            palette.divider,
                        ))
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(rems(0.95))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child("Window backdrop"),
                                )
                                .child(
                                    div().text_size(rems(0.84)).text_color(muted_fg).child(
                                        "Windows 11 translucent surface material",
                                    ),
                                )
                                .when(effective != requested, |this| {
                                    this.child(
                                        div()
                                            .text_xs()
                                            .text_color(warning)
                                            .child(format!("Using {} (fallback)", effective.label())),
                                    )
                                }),
                        ),
                )
                .child(
                    TabBar::new("settings-backdrop")
                        .segmented()
                        .selected_index(backdrop_index)
                        .child(Tab::new().label("Mica"))
                        .child(Tab::new().label("Mica Alt"))
                        .child(Tab::new().label("Solid"))
                        .on_click(move |ix, window, cx| {
                            let mode = match *ix {
                                1 => BackdropMode::MicaAlt,
                                2 => BackdropMode::Solid,
                                _ => BackdropMode::Mica,
                            };
                            backdrop_view.update(cx, |this, cx| {
                                this.set_backdrop_mode(mode, window, cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex()
                .px_5()
                .py_4()
                .border_t_1()
                .border_color(palette.divider)
                .justify_between()
                .items_center()
                .gap_4()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .child(icon_tile(
                            IconName::Sparkles,
                            muted_fg,
                            palette.surface_subtle,
                            palette.divider,
                        ))
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(rems(0.95))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child("Animations"),
                                )
                                .child(
                                    div().text_size(rems(0.84)).text_color(muted_fg).child(
                                        "Subtle ease-out transitions for navigation, toggles, and panels",
                                    ),
                                )
                                .when(os_reduced, |this| {
                                    this.child(
                                        div()
                                            .text_xs()
                                            .text_color(warning)
                                            .child("Paused while Windows animation effects are off"),
                                    )
                                }),
                        ),
                )
                .child(
                    Switch::new("settings-animations")
                        .checked(animations_enabled)
                        .color(cx.theme().primary)
                        .accessibility_label("Toggle animations")
                        .on_change(move |checked, _, cx| {
                            let enabled = *checked;
                            anim_view.update(cx, |this, cx| {
                                this.set_animations_enabled(enabled, cx);
                            });
                        }),
                ),
        );

    let folders_card = v_flex()
        .rounded(theme::RADIUS_CARD)
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.card_border)
        .overflow_hidden()
        .when(game_rows.is_empty(), |this| {
            this.child(
                h_flex()
                    .px_5()
                    .py_4()
                    .gap_4()
                    .items_center()
                    .child(icon_tile(
                        IconName::FolderOpen,
                        muted_fg,
                        palette.surface_subtle,
                        palette.divider,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("Load a catalog to configure game folders."),
                    ),
            )
        })
        .when(!game_rows.is_empty(), |this| {
            this.children(game_rows.into_iter().enumerate().map(
                |(ix, (game_id, game_name, folder))| {
                    let active_path = folder.active_path().map(Path::to_path_buf);
                    let is_override = folder.is_override();
                    let is_verified = active_path.is_some() && folder.is_verified();

                    let (tile_icon, tile_color, tile_bg, status_label, status_bg, status_fg) =
                        if active_path.is_none() {
                            (
                                IconName::FolderOpen,
                                muted_fg,
                                palette.surface_subtle,
                                "Not found",
                                palette.badge_neutral_bg,
                                palette.badge_neutral_fg,
                            )
                        } else if is_verified {
                            (
                                IconName::FolderCheck,
                                success,
                                palette.badge_success_bg,
                                "Verified",
                                palette.badge_success_bg,
                                palette.badge_success_fg,
                            )
                        } else {
                            (
                                IconName::FolderOpen,
                                warning,
                                palette.banner_warning_bg,
                                "Unverified",
                                palette.badge_warning_bg,
                                palette.badge_warning_fg,
                            )
                        };

                    let path_text = active_path
                        .as_deref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Not detected".to_string());

                    let browse_view = view.clone();
                    let browse_gid = game_id.clone();
                    let open_view = view.clone();
                    let open_path = active_path.clone();
                    let reset_view = view.clone();
                    let reset_gid = game_id.clone();

                    h_flex()
                        .px_5()
                        .py_4()
                        .gap_3()
                        .items_center()
                        .justify_between()
                        .when(ix > 0, |this| {
                            this.border_t_1().border_color(palette.divider)
                        })
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_3()
                                .items_center()
                                .child(icon_tile(tile_icon, tile_color, tile_bg, palette.divider))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(rems(0.95))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(fg)
                                                        .child(game_name),
                                                )
                                                .child(mod_list::pill(
                                                    status_label,
                                                    status_bg,
                                                    status_fg,
                                                    cx,
                                                ))
                                                .when(is_override, |this| {
                                                    this.child(mod_list::pill(
                                                        "Override",
                                                        palette.badge_neutral_bg,
                                                        palette.badge_neutral_fg,
                                                        cx,
                                                    ))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_family.clone())
                                                .text_size(rems(0.82))
                                                .text_color(muted_fg)
                                                .child(path_text),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .flex_shrink_0()
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "settings-browse-{game_id}"
                                    )))
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label("Browse…")
                                    .on_click(
                                        move |_, window, cx| {
                                            let gid = browse_gid.clone();
                                            browse_view.update(cx, |this, cx| {
                                                this.pick_game_folder(gid, window, cx);
                                            });
                                        },
                                    ),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "settings-open-{game_id}"
                                    )))
                                    .outline()
                                    .icon(IconName::ExternalLink)
                                    .label("Open")
                                    .disabled(open_path.is_none())
                                    .on_click(
                                        move |_, _, cx| {
                                            if let Some(path) = open_path.clone() {
                                                open_view.update(cx, |this, cx| {
                                                    this.open_folder(path, cx);
                                                });
                                            }
                                        },
                                    ),
                                )
                                .when(is_override, |this| {
                                    this.child(
                                        Button::new(SharedString::from(format!(
                                            "settings-reset-folder-{game_id}"
                                        )))
                                        .ghost()
                                        .icon(IconName::RotateCcw)
                                        .label("Reset")
                                        .on_click(
                                            move |_, _, cx| {
                                                let gid = reset_gid.clone();
                                                reset_view.update(cx, |this, cx| {
                                                    this.reset_game_folder(gid, cx);
                                                });
                                            },
                                        ),
                                    )
                                }),
                        )
                },
            ))
        });

    let catalog_card = v_flex()
        .rounded(theme::RADIUS_CARD)
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.card_border)
        .overflow_hidden()
        .child(
            v_flex()
                .px_5()
                .py_4()
                .gap_3()
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(icon_tile(
                            IconName::Globe,
                            muted_fg,
                            palette.surface_subtle,
                            palette.divider,
                        ))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(rems(0.95))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child("Catalog URL"),
                                )
                                .child(
                                    div()
                                        .text_size(rems(0.84))
                                        .text_color(muted_fg)
                                        .child("Remote HTTPS mod catalog endpoint"),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(catalog_url_input)),
                        )
                        .child(
                            Button::new("save-catalog-url")
                                .outline()
                                .label("Save & refresh")
                                .loading(catalog_loading)
                                .disabled(catalog_loading)
                                .on_click(move |_, _, cx| {
                                    save_view.update(cx, |this, cx| {
                                        let url =
                                            this.catalog_url_input.read(cx).value().to_string();
                                        this.save_catalog_url(url, cx);
                                    });
                                }),
                        ),
                ),
        )
        .child(
            h_flex()
                .px_5()
                .py_3p5()
                .border_t_1()
                .border_color(palette.divider)
                .justify_between()
                .items_center()
                .gap_4()
                .flex_wrap()
                .child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .flex_wrap()
                        .child(icon_tile(
                            IconName::Info,
                            muted_fg,
                            palette.surface_subtle,
                            palette.divider,
                        ))
                        .child(mod_list::pill(source_label, source_bg, source_fg, cx))
                        .child(
                            div()
                                .font_family(mono_family.clone())
                                .text_size(rems(0.82))
                                .text_color(muted_fg)
                                .child(counts_label),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(format!("Fetched {fetched_label}")),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_shrink_0()
                        .child(
                            Button::new("reset-catalog-url")
                                .ghost()
                                .icon(IconName::RotateCcw)
                                .label("Reset default")
                                .disabled(catalog_loading || is_default_url)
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
                            Button::new("settings-refresh-catalog")
                                .outline()
                                .icon(IconName::RefreshCw)
                                .label("Refresh")
                                .loading(catalog_loading)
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
                    .px_5()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .border_t_1()
                    .border_color(palette.divider)
                    .bg(palette.banner_danger_bg)
                    .opacity(cat_err_t)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .xsmall()
                            .text_color(palette.banner_danger_fg),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(palette.banner_danger_fg)
                            .child(format!("Catalog error: {err}")),
                    ),
            )
        })
        .when_some(offline_error, |this, err| {
            let tip = format!("Offline — showing saved catalog: {err}");
            this.child(
                h_flex()
                    .id("settings-offline-banner")
                    .px_5()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .border_t_1()
                    .border_color(palette.divider)
                    .bg(palette.banner_warning_bg)
                    .opacity(offline_t)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(
                        Icon::new(IconName::WifiOff)
                            .xsmall()
                            .text_color(palette.banner_warning_fg),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(palette.banner_warning_fg)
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
        .map(|p| {
            if p.percent.is_finite() {
                p.percent.clamp(0.0, 100.0)
            } else {
                0.0
            }
        })
        .unwrap_or(0.0);
    let update_status = match update_progress {
        Some(_) if update_pct >= 100.0 => "Verifying checksum & preparing restart…".to_string(),
        Some(p) if p.total_bytes > 0 => format!(
            "Downloading update… {}% · {} / {} · {} · {}",
            update_pct.round() as u32,
            format_bytes(p.bytes_downloaded),
            format_bytes(p.total_bytes),
            format_speed(p.speed_bytes_per_sec),
            format_eta(p.eta_seconds),
        ),
        Some(p) => format!(
            "Downloading update… {} · {}",
            format_bytes(p.bytes_downloaded),
            format_speed(p.speed_bytes_per_sec),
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

    let about_card = v_flex()
        .rounded(theme::RADIUS_CARD)
        .bg(palette.surface_card)
        .border_1()
        .border_color(palette.card_border)
        .overflow_hidden()
        .child(
            h_flex()
                .px_5()
                .py_4()
                .gap_3()
                .justify_between()
                .items_center()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .child(
                            img(crate::APP_ICON_ASSET_PATH)
                                .size(px(36.0))
                                .flex_shrink_0()
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            v_flex()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .font_family(mono_family.clone())
                                        .text_size(rems(0.95))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(format!("Rainstaller v{APP_VERSION}")),
                                )
                                .child(div().text_size(rems(0.84)).text_color(muted_fg).child(
                                    "Installs mods directly into the game folder. Disabled mods and original backups stay in <game>/.rainstaller/.",
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .when(up_to_date, |this| {
                            this.child(mod_list::pill(
                                "Up to date",
                                palette.badge_success_bg,
                                palette.badge_success_fg,
                                cx,
                            ))
                        })
                        .child(
                            Button::new("check-for-updates")
                                .outline()
                                                                .icon(IconName::RefreshCw)
                                .label(if app_update.checking {
                                    "Checking…"
                                } else {
                                    "Check for updates"
                                })
                                .loading(app_update.checking)
                                .disabled(app_update.checking || app_update.applying)
                                .on_click(move |_, _, cx| {
                                    check_update_view.update(cx, |this, cx| {
                                        this.check_for_update(cx);
                                    });
                                }),
                        ),
                ),
        )
        .when_some(update_info, |this, info| {
            let latest_label = format!("Update available: {}", format_version(&info.latest_version));
            this.child(
                v_flex()
                    .px_5()
                    .py_4()
                    .gap_2p5()
                    .border_t_1()
                    .border_color(palette.divider)
                    .opacity(upd_avail_t)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(mod_list::pill(
                                latest_label,
                                palette.badge_warning_bg,
                                palette.badge_warning_fg,
                                cx,
                            ))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .when(app_update.applying, |this| {
                                        let cancel_view = cancel_update_view.clone();
                                        this.child(
                                            Button::new("cancel-app-update")
                                                .ghost()
                                                                                                .label("Cancel")
                                                .on_click(move |_, _, cx| {
                                                    cancel_view.update(cx, |this, cx| {
                                                        this.cancel_app_update(cx);
                                                    });
                                                }),
                                        )
                                    })
                                    .child(
                                        Button::new("apply-app-update")
                                            .primary()
                                                                                        .icon(IconName::Download)
                                            .label(if app_update.applying {
                                                "Updating…"
                                            } else {
                                                "Download & install"
                                            })
                                            .loading(app_update.applying)
                                            .disabled(app_update.applying)
                                            .on_click(move |_, _, cx| {
                                                apply_update_view.update(cx, |this, cx| {
                                                    this.apply_app_update(cx);
                                                });
                                            }),
                                    ),
                            ),
                    )
                    .when_some(update_notes_preview.clone(), |this, notes| {
                        this.child(
                            div()
                                .id("app-update-notes")
                                .max_h(px(120.0))
                                .overflow_y_scrollbar()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(notes),
                        )
                    })
                    .when(app_update.applying, |this| {
                        this.child(
                            v_flex()
                                .gap_1p5()
                                .opacity(upd_prog_t)
                                .child(
                                    Progress::new("app-update-progress")
                                        .with_size(Size::XSmall)
                                        .color(cx.theme().primary)
                                        .value(update_pct as f32)
                                        .loading(update_progress.is_none()),
                                )
                                .child(
                                    div()
                                        .font_family(mono_family.clone())
                                        .text_xs()
                                        .text_color(cx.theme().primary)
                                        .child(update_status.clone()),
                                ),
                        )
                    }),
            )
        })
        .when_some(app_update.error.as_deref(), |this, err| {
            let tip = format!("Update error: {err}");
            this.child(
                h_flex()
                    .id("settings-upd-err-banner")
                    .px_5()
                    .py_2p5()
                    .gap_2()
                    .items_center()
                    .border_t_1()
                    .border_color(palette.divider)
                    .bg(palette.banner_danger_bg)
                    .opacity(upd_err_t)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .xsmall()
                            .text_color(palette.banner_danger_fg),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(palette.banner_danger_fg)
                            .child(format!("Update error: {err}")),
                    ),
            )
        })
        .child(
            v_flex()
                .px_5()
                .py_4()
                .gap_3()
                .border_t_1()
                .border_color(palette.divider)
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(icon_tile(
                            IconName::Keyboard,
                            muted_fg,
                            palette.surface_subtle,
                            palette.divider,
                        ))
                        .child(
                            div()
                                .text_size(rems(0.95))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child("Keyboard shortcuts"),
                        ),
                )
                .child(
                    v_flex()
                        .gap_2p5()
                        .pl_12()
                        .child(shortcut_row("Refresh catalog", &["Ctrl+R"], muted_fg, fg))
                        .child(shortcut_row("Open settings", &["Ctrl+,"], muted_fg, fg))
                        .child(shortcut_row("Search mods", &["/", "Ctrl+F"], muted_fg, fg))
                        .child(shortcut_row("Toggle sidebar", &["Ctrl+B"], muted_fg, fg))
                        .child(shortcut_row(
                            "Dismiss dialog, inspector, or settings",
                            &["Esc"],
                            muted_fg,
                            fg,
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
                .px_8()
                .pt_6()
                .pb_12()
                .gap_6()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(rems(1.64))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child("Settings"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted_fg)
                                .child("Configure appearance, game folders, and catalog source."),
                        ),
                )
                .child(
                    v_flex()
                        .child(section_heading("Appearance", fg))
                        .child(appearance_card),
                )
                .child(
                    v_flex()
                        .child(section_heading("Game Folders", fg))
                        .child(folders_card),
                )
                .child(
                    v_flex()
                        .child(section_heading("Catalog Source", fg))
                        .child(catalog_card),
                )
                .child(
                    v_flex()
                        .child(section_heading("About", fg))
                        .child(about_card),
                ),
        )
}

fn shortcut_row(
    desc: &'static str,
    keys: &[&'static str],
    muted_fg: Hsla,
    fg: Hsla,
) -> impl IntoElement {
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(div().text_sm().text_color(fg).child(desc))
        .child(
            h_flex()
                .gap_1()
                .items_center()
                .children(keys.iter().enumerate().flat_map(|(ix, key)| {
                    let sep = (ix > 0).then(|| {
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("or")
                            .into_any_element()
                    });
                    sep.into_iter().chain(std::iter::once(
                        Kbd::label(*key).outline().into_any_element(),
                    ))
                })),
        )
}
