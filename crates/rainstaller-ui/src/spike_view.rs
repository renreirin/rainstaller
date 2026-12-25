use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, Sizable as _, TitleBar,
        badge::Badge,
        button::{Button, ButtonVariants as _},
        h_flex, switch::Switch, v_flex,
    },
    div, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::theme::{
    BackdropMode, ShellPalette, ThemePreference, apply_spike_theme, apply_windows_backdrop,
    read_windows_appearance, window_hwnd,
};

const SIDEBAR_WIDTH: f32 = 220.0;
const SIDEBAR_COLLAPSED_WIDTH: f32 = 48.0;

struct DummyGame {
    id: &'static str,
    name: &'static str,
    path: &'static str,
    updates: usize,
}

const GAMES: &[DummyGame] = &[
    DummyGame {
        id: "gtfo",
        name: "GTFO",
        path: r"D:\SteamLibrary\steamapps\common\GTFO",
        updates: 2,
    },
    DummyGame {
        id: "repo",
        name: "R.E.P.O.",
        path: r"D:\SteamLibrary\steamapps\common\REPO",
        updates: 0,
    },
    DummyGame {
        id: "lethal-company",
        name: "Lethal Company",
        path: r"C:\Program Files (x86)\Steam\steamapps\common\Lethal Company",
        updates: 1,
    },
];

struct DummyMod {
    id: SharedString,
    title: SharedString,
    summary: SharedString,
    role: &'static str,
    version: SharedString,
    size_label: &'static str,
    has_update: bool,
    enabled: bool,
}

fn build_dummy_mods(game_id: &str) -> Vec<DummyMod> {
    (0..30)
        .map(|i| {
            let is_framework = i == 0;
            let num = i + 1;
            DummyMod {
                id: format!("{game_id}-mod-{num:02}").into(),
                title: if is_framework {
                    "BepInExPack".into()
                } else {
                    format!("Sample Mod {num:02}").into()
                },
                summary: if is_framework {
                    "Core Unity modding framework required by plugins.".into()
                } else {
                    format!("Spike row {num:02} for uniform_list layout and Mica readability check.")
                        .into()
                },
                role: if is_framework { "Framework" } else { "Plugin" },
                version: format!("v1.{}.{num}", i % 5).into(),
                size_label: if is_framework { "14.2 MB" } else { "148 KB" },
                has_update: i == 1 || i == 4,
                enabled: i < 6,
            }
        })
        .collect()
}

pub struct SpikeView {
    active_game_id: &'static str,
    sidebar_collapsed: bool,
    theme_pref: ThemePreference,
    requested_backdrop: BackdropMode,
    effective_backdrop: BackdropMode,
    palette: ShellPalette,
    mods: Vec<DummyMod>,
    list_scroll: UniformListScrollHandle,
}

impl SpikeView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme_pref = ThemePreference::System;
        let requested_backdrop = BackdropMode::Mica;
        let (system_is_dark, _) = read_windows_appearance();
        let is_dark = theme_pref.resolve_dark(system_is_dark);

        let effective_backdrop = window_hwnd(window)
            .map(|hwnd| apply_windows_backdrop(hwnd, requested_backdrop, is_dark))
            .unwrap_or(BackdropMode::Solid);

        let palette = apply_spike_theme(theme_pref, effective_backdrop, cx);
        let active_game_id = GAMES[0].id;

        Self {
            active_game_id,
            sidebar_collapsed: false,
            theme_pref,
            requested_backdrop,
            effective_backdrop,
            palette,
            mods: build_dummy_mods(active_game_id),
            list_scroll: UniformListScrollHandle::new(),
        }
    }

    fn sync_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (system_is_dark, _) = read_windows_appearance();
        let is_dark = self.theme_pref.resolve_dark(system_is_dark);
        self.effective_backdrop = window_hwnd(window)
            .map(|hwnd| apply_windows_backdrop(hwnd, self.requested_backdrop, is_dark))
            .unwrap_or(BackdropMode::Solid);
        window.set_background_appearance(self.effective_backdrop.window_background());
        self.palette = apply_spike_theme(self.theme_pref, self.effective_backdrop, cx);
        cx.notify();
    }

    fn active_game(&self) -> &'static DummyGame {
        GAMES
            .iter()
            .find(|g| g.id == self.active_game_id)
            .unwrap_or(&GAMES[0])
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let backdrop_label = if self.effective_backdrop == self.requested_backdrop {
            self.effective_backdrop.label().to_string()
        } else {
            format!(
                "{} (fallback)",
                self.effective_backdrop.label()
            )
        };

        TitleBar::new()
            .bg(self.palette.chrome_bg)
            .border_color(gpui_kit::Hsla::transparent_black())
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .pr_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(IconName::Package)
                                    .small()
                                    .text_color(cx.theme().primary),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child("Rainstaller"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(cx.theme().radius)
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Catalog: Spike"),
                            )
                            .child(
                                Button::new("cycle-theme")
                                    .ghost()
                                    .xsmall()
                                    .icon(match self.theme_pref {
                                        ThemePreference::System => IconName::Monitor,
                                        ThemePreference::Light => IconName::Sun,
                                        ThemePreference::Dark => IconName::Moon,
                                    })
                                    .label(self.theme_pref.label())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.theme_pref = this.theme_pref.next();
                                        this.sync_appearance(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("cycle-backdrop")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Layers)
                                    .label(backdrop_label)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.requested_backdrop = this.requested_backdrop.next();
                                        this.sync_appearance(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let collapsed = self.sidebar_collapsed;
        let width = if collapsed {
            px(SIDEBAR_COLLAPSED_WIDTH)
        } else {
            px(SIDEBAR_WIDTH)
        };

        v_flex()
            .w(width)
            .flex_shrink_0()
            .h_full()
            .bg(self.palette.chrome_bg)
            .px_2()
            .py_2()
            .justify_between()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .px_1()
                            .child(
                                Button::new("toggle-sidebar")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Menu)
                                    .tooltip("Toggle sidebar")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sidebar_collapsed = !this.sidebar_collapsed;
                                        cx.notify();
                                    })),
                            )
                            .when(!collapsed, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(cx.theme().muted_foreground)
                                        .child("GAMES"),
                                )
                            }),
                    )
                    .child(
                        v_flex().gap_1().children(GAMES.iter().map(|game| {
                            let is_active = game.id == self.active_game_id;
                            let game_id = game.id;
                            let nav_bg = if is_active {
                                self.palette.active_nav_bg
                            } else {
                                gpui_kit::Hsla::transparent_black()
                            };
                            let hover_bg = self.palette.row_hover_bg;

                            h_flex()
                                .id(SharedString::from(format!("nav-game-{game_id}")))
                                .relative()
                                .h_9()
                                .px_2()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .rounded(cx.theme().radius)
                                .bg(nav_bg)
                                .cursor_pointer()
                                .hover(move |style| style.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.active_game_id != game_id {
                                        this.active_game_id = game_id;
                                        this.mods = build_dummy_mods(game_id);
                                        cx.notify();
                                    }
                                }))
                                .when(is_active, |this| {
                                    this.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top_2()
                                            .bottom_2()
                                            .w(px(3.0))
                                            .rounded_full()
                                            .bg(self.palette.accent_bar),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .min_w_0()
                                        .child(
                                            Icon::new(IconName::Gamepad2)
                                                .small()
                                                .text_color(if is_active {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                }),
                                        )
                                        .when(!collapsed, |this| {
                                            this.child(
                                                div()
                                                    .truncate()
                                                    .text_sm()
                                                    .font_weight(if is_active {
                                                        gpui_kit::FontWeight::SEMIBOLD
                                                    } else {
                                                        gpui_kit::FontWeight::NORMAL
                                                    })
                                                    .text_color(cx.theme().foreground)
                                                    .child(game.name),
                                            )
                                        }),
                                )
                                .when(!collapsed && game.updates > 0, |this| {
                                    this.child(
                                        Badge::new()
                                            .count(game.updates)
                                            .color(cx.theme().primary),
                                    )
                                })
                        })),
                    ),
            )
            .child(
                v_flex()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("nav-settings")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .when(!collapsed, |this| this.label("Settings"))
                            .tooltip("Settings"),
                    ),
            )
    }

    fn render_content(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let game = self.active_game();
        let enabled_count = self.mods.iter().filter(|m| m.enabled).count();
        let mod_count = self.mods.len();
        let view = cx.entity().clone();
        let hover_bg = self.palette.row_hover_bg;
        let border_color = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let success = cx.theme().success;
        let warning = cx.theme().warning;
        let mono_family = cx.theme().mono_font_family.clone();
        let radius = cx.theme().radius;

        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .rounded_tl(cx.theme().radius_lg)
            .border_t_1()
            .border_l_1()
            .border_color(self.palette.sheet_border)
            .bg(self.palette.sheet_bg)
            .child(
                h_flex()
                    .px_4()
                    .py_3()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(border_color)
                    .child(
                        v_flex()
                            .gap_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(game.name),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded(radius)
                                            .border_1()
                                            .border_color(border_color)
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(format!("{enabled_count}/{mod_count} enabled")),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .min_w_0()
                                    .child(Icon::new(IconName::FolderCheck).xsmall().text_color(success))
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(mono_family.clone())
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(game.path),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                Button::new("refresh-catalog")
                                    .outline()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label("Refresh"),
                            )
                            .when(game.updates > 0, |this| {
                                this.child(
                                    Button::new("update-all")
                                        .primary()
                                        .small()
                                        .icon(IconName::ArrowUp)
                                        .label(format!("Update All ({})", game.updates)),
                                )
                            }),
                    ),
            )
            .child(
                div().flex_1().min_h_0().w_full().child(
                    uniform_list("spike-mod-list", mod_count, move |range, _, cx| {
                        let view_read = view.read(cx);
                        range
                            .map(|ix| {
                                let item = &view_read.mods[ix];
                                let mod_id = item.id.clone();
                                let title = item.title.clone();
                                let summary = item.summary.clone();
                                let version = item.version.clone();
                                let role = item.role;
                                let size_label = item.size_label;
                                let has_update = item.has_update;
                                let enabled = item.enabled;
                                let toggle_view = view.clone();
                                let toggle_id = mod_id.clone();
                                let a11y_label = format!("Toggle {}", item.title);

                                h_flex()
                                    .id(SharedString::from(format!("row-{mod_id}")))
                                    .w_full()
                                    .h(px(52.0))
                                    .px_4()
                                    .gap_3()
                                    .items_center()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(border_color)
                                    .hover(move |style| style.bg(hover_bg))
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .items_center()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .size_2()
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .bg(if enabled { success } else { muted_fg }),
                                            )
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
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        gpui_kit::FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(fg)
                                                                    .child(title),
                                                            )
                                                            .child(
                                                                div()
                                                                    .px_1p5()
                                                                    .rounded(radius)
                                                                    .border_1()
                                                                    .border_color(border_color)
                                                                    .text_xs()
                                                                    .text_color(muted_fg)
                                                                    .child(role),
                                                            )
                                                            .when(has_update, |this| {
                                                                this.child(
                                                                    div()
                                                                        .px_1p5()
                                                                        .rounded(radius)
                                                                        .border_1()
                                                                        .border_color(warning)
                                                                        .text_xs()
                                                                        .text_color(warning)
                                                                        .child("Update"),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_xs()
                                                            .text_color(muted_fg)
                                                            .child(summary),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                div()
                                                    .font_family(mono_family.clone())
                                                    .text_xs()
                                                    .text_color(muted_fg)
                                                    .child(format!("{version} · {size_label}")),
                                            )
                                            .child(
                                                Switch::new(SharedString::from(format!(
                                                    "sw-{mod_id}"
                                                )))
                                                .checked(enabled)
                                                .color(primary)
                                                .accessibility_label(a11y_label)
                                                .on_change(move |checked, _, cx| {
                                                    let checked = *checked;
                                                    let toggle_id = toggle_id.clone();
                                                    toggle_view.update(cx, |this, cx| {
                                                        if let Some(m) = this
                                                            .mods
                                                            .iter_mut()
                                                            .find(|m| m.id == toggle_id)
                                                        {
                                                            m.enabled = checked;
                                                            cx.notify();
                                                        }
                                                    });
                                                }),
                                            ),
                                    )
                            })
                            .collect::<Vec<_>>()
                    })
                    .track_scroll(&self.list_scroll)
                    .size_full(),
                ),
            )
    }
}

impl Render for SpikeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(self.palette.chrome_bg)
            .text_color(cx.theme().foreground)
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .child(self.render_sidebar(cx))
                    .child(self.render_content(cx)),
            )
    }
}
