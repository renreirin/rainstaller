use std::path::Path;

use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    rems,
};
use rainstaller_core::CatalogSource;

use crate::{
    state::{self, AppModel},
    theme,
    window::RainstallerWindow,
};

pub fn render_game_header(
    view: Entity<RainstallerWindow>,
    app: &AppModel,
    cx: &App,
) -> impl IntoElement + use<> {
    let palette = theme::shell_palette(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let success = palette.badge_success_fg;
    let warning = palette.badge_warning_fg;
    let mono_family = cx.theme().mono_font_family.clone();
    let hover_bg = palette.tonal_hover_bg;

    let active_game = app.active_game();
    let game_id = active_game.map(|g| g.id.clone());
    let title = active_game
        .map(|g| g.name.clone())
        .unwrap_or_else(|| "Rainstaller".to_string());
    let counts = game_id
        .as_deref()
        .map(|id| app.counts_for_game(id))
        .unwrap_or_default();
    let folder = game_id
        .as_deref()
        .map(|id| app.folder_info(id))
        .unwrap_or_default();
    let active_path = folder.active_path().map(Path::to_path_buf);
    let is_verified = active_path.is_some() && folder.is_verified();

    let refresh_view = view.clone();
    let update_all_view = view.clone();
    let update_all_game_id = game_id.clone();

    let header_row = h_flex()
        .px_6()
        .pt_6()
        .pb_4()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(rems(1.64))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(title),
                        )
                        .when(active_game.is_some(), |this| {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded(theme::RADIUS_PILL)
                                    .bg(palette.surface_subtle)
                                    .border_1()
                                    .border_color(palette.divider)
                                    .text_size(rems(0.84))
                                    .text_color(muted_fg)
                                    .child(format!("{}/{} enabled", counts.enabled, counts.all)),
                            )
                        }),
                )
                .when_some(game_id.clone(), |this, gid| {
                    let chip_view = view.clone();
                    let pick_view = view.clone();
                    let chip_gid = gid.clone();
                    let pick_gid = gid.clone();
                    let path_for_click = active_path.clone();
                    let has_path = active_path.is_some();
                    let path_label = active_path
                        .as_deref()
                        .map(state::compact_path)
                        .unwrap_or_else(|| "Select game folder".to_string());
                    let chip_tip = if has_path {
                        "Open game folder"
                    } else {
                        "Select game folder"
                    };

                    this.child(
                        h_flex()
                            .min_w_0()
                            .gap_1p5()
                            .items_center()
                            .child(
                                h_flex()
                                    .id(SharedString::from(format!("folder-chip-{gid}")))
                                    .min_w_0()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(theme::RADIUS_PILL)
                                    .bg(palette.surface_subtle)
                                    .border_1()
                                    .border_color(palette.card_border)
                                    .items_center()
                                    .cursor_pointer()
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(chip_tip).build(window, cx)
                                    })
                                    .hover(move |style| style.bg(hover_bg))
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
                                        .xsmall()
                                        .text_color(if is_verified { success } else { warning }),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_family.clone())
                                            .text_xs()
                                            .text_color(if has_path { muted_fg } else { fg })
                                            .child(path_label),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("folder-pick-{gid}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(if has_path {
                                        IconName::Pencil
                                    } else {
                                        IconName::FolderOpen
                                    })
                                    .tooltip(if has_path {
                                        "Change game folder"
                                    } else {
                                        "Choose game folder"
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
                .gap_2()
                .items_center()
                .flex_shrink_0()
                .child(
                    Button::new("refresh-catalog")
                        .outline()
                        .small()
                        .icon(IconName::RefreshCw)
                        .label("Refresh")
                        .loading(app.catalog_loading)
                        .tooltip("Refresh catalog (Ctrl+R)")
                        .on_click(move |_, _, cx| {
                            refresh_view.update(cx, |this, cx| {
                                this.refresh_catalog(true, cx);
                            });
                        }),
                )
                .when(counts.updates > 0, |this| {
                    let update_gid = update_all_game_id.clone();
                    this.child(
                        Button::new("update-all")
                            .primary()
                            .small()
                            .icon(IconName::ArrowDownToLine)
                            .label(format!("Update All ({})", counts.updates))
                            .disabled(app.updating_all)
                            .on_click(move |_, _, cx| {
                                if let Some(gid) = update_gid.clone() {
                                    update_all_view.update(cx, |this, cx| {
                                        this.update_all(gid, cx);
                                    });
                                }
                            }),
                    )
                }),
        );

    let status_banner = if let Some(err) = app.catalog_error.as_deref() {
        let retry_view = view.clone();
        Some(
            h_flex()
                .mx_6()
                .mb_4()
                .px_3p5()
                .py_2()
                .gap_2p5()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_BANNER)
                .bg(palette.banner_danger_bg)
                .border_1()
                .border_color(palette.banner_danger_border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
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
                .child(
                    Button::new("retry-catalog-error")
                        .outline()
                        .xsmall()
                        .label("Retry")
                        .on_click(move |_, _, cx| {
                            retry_view.update(cx, |this, cx| {
                                this.refresh_catalog(true, cx);
                            });
                        }),
                ),
        )
    } else if matches!(
        app.catalog_source,
        CatalogSource::Cache | CatalogSource::None
    ) && let Some(err) = app.offline_error.as_deref()
    {
        let notice = if app.catalog_source == CatalogSource::Cache {
            format!("Showing cached catalog (offline): {err}")
        } else {
            format!("Offline and no cached catalog available: {err}")
        };
        let retry_view = view.clone();
        Some(
            h_flex()
                .mx_6()
                .mb_4()
                .px_3p5()
                .py_2()
                .gap_2p5()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_BANNER)
                .bg(palette.banner_warning_bg)
                .border_1()
                .border_color(palette.banner_warning_border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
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
                                .child(notice),
                        ),
                )
                .child(
                    Button::new("retry-catalog-offline")
                        .outline()
                        .xsmall()
                        .label("Retry")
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
                .mx_6()
                .mb_4()
                .px_3p5()
                .py_2()
                .gap_2p5()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_BANNER)
                .bg(palette.banner_warning_bg)
                .border_1()
                .border_color(palette.banner_warning_border)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .xsmall()
                                .text_color(palette.banner_warning_fg),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(palette.banner_warning_fg)
                                .child(
                                    "Game folder not verified — choose your installation folder before installing mods.",
                                ),
                        ),
                )
                .child(
                    Button::new(SharedString::from(format!("strip-pick-folder-{gid}")))
                        .outline()
                        .xsmall()
                        .label("Choose folder…")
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
