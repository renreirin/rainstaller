use std::path::Path;

use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _,
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{Input, InputState},
        kbd::Kbd,
        scroll::ScrollableElement as _,
        v_flex,
    },
    div, prelude::FluentBuilder as _, px,
};
use rainstaller_core::{APP_VERSION, CatalogSource, DEFAULT_CATALOG_URL};

use crate::{
    mod_list,
    state::AppModel,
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

pub fn render_settings(
    view: Entity<RainstallerWindow>,
    app: &AppModel,
    catalog_url_input: &Entity<InputState>,
    cx: &App,
) -> impl IntoElement {
    let palette = theme::shell_palette(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let success = cx.theme().success;
    let warning = cx.theme().warning;
    let danger = cx.theme().danger;
    let border_color = cx.theme().border;
    let radius_lg = cx.theme().radius_lg;
    let mono_family = cx.theme().mono_font_family.clone();

    let current_pref = app.theme_pref;
    let requested = app.requested_backdrop;
    let effective = app.effective_backdrop;

    let games = app.games();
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

    let (source_label, source_bg, source_fg) = match app.catalog_source {
        CatalogSource::Remote => ("Remote", palette.badge_success_bg, palette.badge_success_fg),
        CatalogSource::Cache => (
            "Cached offline",
            palette.badge_warning_bg,
            palette.badge_warning_fg,
        ),
        CatalogSource::None => (
            "Unavailable",
            palette.badge_neutral_bg,
            palette.badge_neutral_fg,
        ),
    };

    let save_view = view.clone();
    let reset_url_view = view.clone();
    let refresh_view = view.clone();

    let appearance_card = v_flex()
        .gap_3()
        .p_4()
        .rounded(radius_lg)
        .bg(palette.surface_card)
        .border_1()
        .border_color(border_color)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child("Appearance"),
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_4()
                .child(div().text_sm().text_color(muted_fg).child("Theme"))
                .child(h_flex().gap_1().children(
                    [
                        ThemePreference::System,
                        ThemePreference::Light,
                        ThemePreference::Dark,
                    ]
                    .into_iter()
                    .map(|pref| {
                        let active = pref == current_pref;
                        let btn_view = view.clone();
                        let btn = Button::new(SharedString::from(format!(
                            "settings-theme-{}",
                            pref.label()
                        )))
                        .small()
                        .label(pref.label())
                        .when(active, |b| b.icon(IconName::Check))
                        .on_click(move |_, window, cx| {
                            btn_view.update(cx, |this, cx| {
                                this.set_theme_preference(pref, window, cx);
                            });
                        });
                        if active { btn.primary() } else { btn.outline() }
                    }),
                )),
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_4()
                .child(
                    v_flex()
                        .gap_0p5()
                        .child(div().text_sm().text_color(muted_fg).child("Window backdrop"))
                        .when(effective != requested, |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(warning)
                                    .child(format!("{} (fallback)", effective.label())),
                            )
                        }),
                )
                .child(h_flex().gap_1().children(
                    [
                        BackdropMode::Mica,
                        BackdropMode::MicaAlt,
                        BackdropMode::Solid,
                    ]
                    .into_iter()
                    .map(|mode| {
                        let active = mode == requested;
                        let btn_view = view.clone();
                        let btn = Button::new(SharedString::from(format!(
                            "settings-backdrop-{}",
                            mode.label()
                        )))
                        .small()
                        .label(mode.label())
                        .when(active, |b| b.icon(IconName::Check))
                        .on_click(move |_, window, cx| {
                            btn_view.update(cx, |this, cx| {
                                this.set_backdrop_mode(mode, window, cx);
                            });
                        });
                        if active { btn.primary() } else { btn.outline() }
                    }),
                )),
        );

    let folders_card = v_flex()
        .gap_3()
        .p_4()
        .rounded(radius_lg)
        .bg(palette.surface_card)
        .border_1()
        .border_color(border_color)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child("Game Folders"),
        )
        .when(games.is_empty(), |this| {
            this.child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("Load a catalog to configure game folders."),
            )
        })
        .when(!games.is_empty(), |this| {
            this.child(v_flex().gap_2p5().children(games.iter().enumerate().map(
                |(ix, game)| {
                    let folder = app.folder_info(&game.id);
                    let active_path = folder.active_path().map(Path::to_path_buf);
                    let is_override = folder.is_override();
                    let is_verified = active_path.is_some() && folder.is_verified();

                    let (dot_color, status_label, status_bg, status_fg) = if active_path.is_none() {
                        (
                            muted_fg,
                            "Not found",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
                        )
                    } else if is_verified {
                        (
                            success,
                            "Verified",
                            palette.badge_success_bg,
                            palette.badge_success_fg,
                        )
                    } else {
                        (
                            warning,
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
                    let browse_gid = game.id.clone();
                    let open_view = view.clone();
                    let open_path = active_path.clone();
                    let reset_view = view.clone();
                    let reset_gid = game.id.clone();

                    v_flex()
                        .gap_1p5()
                        .when(ix > 0, |this| {
                            this.pt_2p5().border_t_1().border_color(border_color)
                        })
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .size_2()
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .child(game.name.clone()),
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
                                    h_flex()
                                        .gap_1p5()
                                        .flex_shrink_0()
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "settings-browse-{}",
                                                game.id
                                            )))
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::FolderOpen)
                                            .label("Browse…")
                                            .on_click(move |_, window, cx| {
                                                let gid = browse_gid.clone();
                                                browse_view.update(cx, |this, cx| {
                                                    this.pick_game_folder(gid, window, cx);
                                                });
                                            }),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "settings-open-{}",
                                                game.id
                                            )))
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::ExternalLink)
                                            .label("Open")
                                            .disabled(open_path.is_none())
                                            .on_click(move |_, _, cx| {
                                                if let Some(path) = open_path.clone() {
                                                    open_view.update(cx, |this, cx| {
                                                        this.open_folder(path, cx);
                                                    });
                                                }
                                            }),
                                        )
                                        .when(is_override, |this| {
                                            this.child(
                                                Button::new(SharedString::from(format!(
                                                    "settings-reset-folder-{}",
                                                    game.id
                                                )))
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::RotateCcw)
                                                .label("Reset")
                                                .on_click(move |_, _, cx| {
                                                    let gid = reset_gid.clone();
                                                    reset_view.update(cx, |this, cx| {
                                                        this.reset_game_folder(gid, cx);
                                                    });
                                                }),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .pl_4()
                                .font_family(mono_family.clone())
                                .text_xs()
                                .text_color(muted_fg)
                                .child(path_text),
                        )
                },
            )))
        });

    let catalog_card = v_flex()
        .gap_3()
        .p_4()
        .rounded(radius_lg)
        .bg(palette.surface_card)
        .border_1()
        .border_color(border_color)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child("Catalog Source"),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w_0().child(Input::new(catalog_url_input).small()))
                .child(
                    Button::new("save-catalog-url")
                        .primary()
                        .small()
                        .label("Save & refresh")
                        .on_click(move |_, _, cx| {
                            save_view.update(cx, |this, cx| {
                                let url = this.catalog_url_input.read(cx).value().to_string();
                                this.save_catalog_url(url, cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .flex_wrap()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(mod_list::pill(source_label, source_bg, source_fg, cx))
                        .child(
                            div()
                                .font_family(mono_family.clone())
                                .text_xs()
                                .text_color(muted_fg)
                                .child(format!("{game_count} games · {mod_count} mods")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(format!("Fetched: {fetched_label}")),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_shrink_0()
                        .child(
                            Button::new("reset-catalog-url")
                                .ghost()
                                .xsmall()
                                .icon(IconName::RotateCcw)
                                .label("Reset default")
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
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .label("Refresh")
                                .loading(app.catalog_loading)
                                .on_click(move |_, _, cx| {
                                    refresh_view.update(cx, |this, cx| {
                                        this.refresh_catalog(true, cx);
                                    });
                                }),
                        ),
                ),
        )
        .when_some(app.catalog_error.as_deref(), |this, err| {
            this.child(
                div()
                    .text_xs()
                    .text_color(danger)
                    .child(format!("Catalog error: {err}")),
            )
        })
        .when_some(app.offline_error.as_deref(), |this, err| {
            this.child(
                div()
                    .text_xs()
                    .text_color(warning)
                    .child(format!("Offline fallback: {err}")),
            )
        });

    let about_card = v_flex()
        .gap_3()
        .p_4()
        .rounded(radius_lg)
        .bg(palette.surface_card)
        .border_1()
        .border_color(border_color)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .child("About"),
        )
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .font_family(mono_family)
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(format!("Rainstaller v{APP_VERSION}")),
                )
                .child(
                    div().text_xs().text_color(muted_fg).child(
                        "Managed Toggle engine — disabled mods and original backups live inside <game>/.rainstaller/.",
                    ),
                ),
        )
        .child(
            v_flex()
                .gap_1p5()
                .pt_2()
                .border_t_1()
                .border_color(border_color)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted_fg)
                        .child("Keyboard Shortcuts"),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(shortcut_row("Refresh catalog", &["Ctrl+R"], muted_fg, fg))
                        .child(shortcut_row("Open settings", &["Ctrl+,"], muted_fg, fg))
                        .child(shortcut_row("Search mods", &["/", "Ctrl+F"], muted_fg, fg))
                        .child(shortcut_row("Toggle sidebar", &["Ctrl+B"], muted_fg, fg))
                        .child(shortcut_row(
                            "Dismiss dialog or inspector",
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
                .max_w(px(760.0))
                .mx_auto()
                .px_6()
                .py_5()
                .gap_5()
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xl()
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
                .child(appearance_card)
                .child(folders_card)
                .child(catalog_card)
                .child(about_card),
        )
}

fn shortcut_row(
    desc: &'static str,
    keys: &[&'static str],
    muted_fg: gpui_kit::Hsla,
    fg: gpui_kit::Hsla,
) -> impl IntoElement {
    h_flex()
        .justify_between()
        .items_center()
        .gap_4()
        .child(div().text_xs().text_color(fg).child(desc))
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
                    sep.into_iter()
                        .chain(std::iter::once(Kbd::label(*key).outline().into_any_element()))
                })),
        )
}
