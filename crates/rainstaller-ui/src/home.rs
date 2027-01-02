use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::Path,
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    App, Bounds, ClickEvent, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window,
    assets::IconName,
    base::ElementExt as _,
    component::{ActiveTheme as _, Icon, h_flex, scroll::ScrollableElement as _, v_flex},
    div, point,
    prelude::FluentBuilder as _,
    px,
};
use rainstaller_core::GameState;

use crate::{
    controls::{self, Tone},
    game_header, motion,
    state::{self, AppModel, GameFolderInfo, ModFilter, OpenContextMenu, OpsModel},
    theme,
    window::RainstallerWindow,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeAttentionRoute {
    pub label: &'static str,
    pub game_id: String,
    pub filter: ModFilter,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HomeAttention {
    pub missing_folder_games: Vec<String>,
    pub first_missing_folder_game_id: Option<String>,
    pub pending_update_count: usize,
    pub first_update_game_id: Option<String>,
}

impl HomeAttention {
    pub fn needs_attention(&self) -> bool {
        !self.missing_folder_games.is_empty() || self.pending_update_count > 0
    }

    pub fn primary_route(&self) -> Option<HomeAttentionRoute> {
        if let Some(gid) = &self.first_missing_folder_game_id {
            Some(HomeAttentionRoute {
                label: "Fix folders",
                game_id: gid.clone(),
                filter: ModFilter::All,
            })
        } else if self.pending_update_count > 0
            && let Some(gid) = &self.first_update_game_id
        {
            Some(HomeAttentionRoute {
                label: "Review updates",
                game_id: gid.clone(),
                filter: ModFilter::Updates,
            })
        } else {
            None
        }
    }

    pub fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        let missing = self.missing_folder_games.len();
        if missing == 1 {
            parts.push("1 game folder missing".to_string());
        } else if missing > 1 {
            parts.push(format!("{missing} game folders missing"));
        }
        let updates = self.pending_update_count;
        if updates == 1 {
            parts.push("1 mod update available".to_string());
        } else if updates > 1 {
            parts.push(format!("{updates} mod updates available"));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }
}

pub fn format_enabled_count(enabled: usize) -> String {
    if enabled == 0 {
        "No mods enabled".to_string()
    } else {
        format!("{enabled} enabled")
    }
}

pub fn game_has_missing_configured_folder(
    folder: &GameFolderInfo,
    game_state: Option<&GameState>,
) -> bool {
    if folder.is_verified() {
        return false;
    }
    let has_deployed_root = game_state
        .and_then(|gs| gs.deployed_root.as_ref())
        .is_some_and(|p| !p.as_os_str().is_empty());
    folder.active_path().is_some() || has_deployed_root
}

pub fn compute_home_attention(app: &AppModel) -> HomeAttention {
    let mut attention = HomeAttention::default();
    for game in app.games() {
        let folder = app.folder_info(&game.id);
        let gs = app.game_state(&game.id);
        if game_has_missing_configured_folder(&folder, gs) {
            attention.missing_folder_games.push(game.name.clone());
            if attention.first_missing_folder_game_id.is_none() {
                attention.first_missing_folder_game_id = Some(game.id.clone());
            }
        }
        let counts = app.counts_for_game(&game.id);
        if counts.updates > 0 {
            attention.pending_update_count += counts.updates;
            if attention.first_update_game_id.is_none() {
                attention.first_update_game_id = Some(game.id.clone());
            }
        }
    }
    attention
}

struct HomeGameCardData {
    id: String,
    name: String,
    path: Option<std::path::PathBuf>,
    is_verified: bool,
    missing_configured_folder: bool,
    enabled: usize,
    updates: usize,
    busy: bool,
    launching: bool,
    can_play: bool,
}

/// Reconcile persistent keyed card focus handles against the current game list:
/// preserves existing handles across repaints/reorders and prunes removed games.
pub fn reconcile_card_focus_handles<T>(
    handles: &mut HashMap<String, T>,
    game_ids: &[String],
    mut make_handle: impl FnMut() -> T,
) {
    let active: HashSet<&str> = game_ids.iter().map(String::as_str).collect();
    handles.retain(|id, _| active.contains(id.as_str()));
    for id in game_ids {
        handles.entry(id.clone()).or_insert_with(&mut make_handle);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_home(
    view: Entity<RainstallerWindow>,
    app_entity: &Entity<AppModel>,
    ops_entity: &Entity<OpsModel>,
    pane_focus: &FocusHandle,
    card_focus_handles: &HashMap<String, FocusHandle>,
    home_cards_cue: &motion::MotionCue,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let (catalog_loading, catalog_error, attention, cards) = {
        let app = app_entity.read(cx);
        let ops = ops_entity.read(cx);
        let attention = compute_home_attention(app);
        let cards: Vec<HomeGameCardData> = app
            .games()
            .iter()
            .map(|game| {
                let folder = app.folder_info(&game.id);
                let gs = app.game_state(&game.id);
                let counts = app.counts_for_game(&game.id);
                let path = folder.active_path().map(Path::to_path_buf);
                let is_verified = path.is_some() && folder.is_verified();
                let missing_configured_folder = game_has_missing_configured_folder(&folder, gs);
                HomeGameCardData {
                    id: game.id.clone(),
                    name: game.name.clone(),
                    path,
                    is_verified,
                    missing_configured_folder,
                    enabled: counts.enabled,
                    updates: counts.updates,
                    busy: ops.has_active_game_op(&game.id),
                    launching: ops.is_launching(&game.id),
                    can_play: app.can_play_game(&game.id, ops),
                }
            })
            .collect();
        (
            app.catalog_loading,
            app.catalog_error.clone(),
            attention,
            cards,
        )
    };

    let p = theme::shell_palette(cx);
    let mono_family = cx.theme().mono_font_family.clone();
    let import_view = view.clone();

    let header_row = h_flex()
        .w_full()
        .justify_between()
        .items_center()
        .gap_4()
        .child(
            div()
                .font_family(theme::DISPLAY_FONT)
                .text_size(px(26.0))
                .font_weight(theme::LABEL_WEIGHT)
                .text_color(p.ink)
                .child("Home"),
        )
        .child(
            controls::button_motion(
                "home-import-loadout",
                "Import loadout",
                Some(IconName::Import),
                "home-import-loadout",
                Tone::Plain,
                false,
                false,
                &p,
            )
            .tooltip(|window, cx| controls::tooltip("Import a co-op loadout code", window, cx))
            .on_click(move |_, window, cx| {
                import_view.update(cx, |this, cx| {
                    this.open_import_loadout_dialog(window, cx);
                });
            }),
        );

    let error_banner = catalog_error.map(|err| {
        let retry_view = view.clone();
        let text = format!("Catalog error: {err}");
        let tip = text.clone();
        h_flex()
            .w_full()
            .px(px(14.0))
            .py(px(9.0))
            .gap_3()
            .items_center()
            .justify_between()
            .rounded(theme::RADIUS_CARD)
            .bg(p.banner_danger_bg)
            .border_1()
            .border_color(p.banner_danger_border)
            .child(
                h_flex()
                    .id("home-cat-err-text")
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
                    "home-retry-catalog",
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
            )
    });

    let attention_banner = if attention.needs_attention()
        && let Some(route) = attention.primary_route()
    {
        let summary = attention.summary().unwrap_or_default();
        let action_view = view.clone();
        let route_gid = route.game_id;
        let route_filter = route.filter;
        Some(
            h_flex()
                .id("home-attention-banner")
                .w_full()
                .px(px(14.0))
                .py(px(9.0))
                .gap_3()
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_CARD)
                .bg(p.banner_warning_bg)
                .border_1()
                .border_color(p.banner_warning_border)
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
                                .child(summary),
                        ),
                )
                .child(
                    controls::button_small(
                        "home-attention-action",
                        route.label,
                        None,
                        Tone::Plain,
                        false,
                        false,
                        &p,
                    )
                    .on_click(move |_, window, cx| {
                        let gid = route_gid.clone();
                        action_view.update(cx, |this, cx| {
                            this.select_game_with_filter(gid, route_filter, window, cx);
                        });
                    }),
                ),
        )
    } else {
        None
    };

    let base_dur = Duration::from_millis(motion::BASE_MS);
    let layer = p.layer;
    let layer_strong = p.layer_strong;
    let stroke_strong = p.stroke_strong;
    let card_elements: Vec<_> = cards
        .into_iter()
        .enumerate()
        .map(|(idx, card)| {
            let game_id = card.id;
            let nav_id = game_id.clone();
            let play_gid = game_id.clone();
            let ctx_gid = game_id.clone();
            let card_view = view.clone();
            let play_view = view.clone();
            let ctx_view = view.clone();
            let play_disabled = !card.can_play;
            let play_tip = if card.launching {
                format!("Launching {}…", card.name)
            } else if card.busy {
                "Wait for active mod operation to finish".to_string()
            } else if !card.is_verified {
                "Set a valid game folder to play".to_string()
            } else {
                format!("Launch {}", card.name)
            };
            let enabled_label = format_enabled_count(card.enabled);
            let folder_label = card
                .path
                .as_deref()
                .map(state::compact_path)
                .unwrap_or_else(|| "Folder not set".to_string());
            let (folder_icon, folder_color) = if card.is_verified {
                (IconName::FolderCheck, p.success)
            } else if card.missing_configured_folder {
                (IconName::TriangleAlert, p.warning)
            } else {
                (IconName::FolderOpen, p.faint)
            };
            let update_label = if card.updates == 1 {
                "1 update".to_string()
            } else {
                format!("{} updates", card.updates)
            };
            let card_focus = card_focus_handles.get(&game_id).cloned();
            let card_focus_click = card_focus.clone();
            let card_aria_label = SharedString::from(format!("Open {}", card.name));
            let accent = p.accent;

            let card_icon_key = SharedString::from(format!("home-card-icon-{game_id}"));
            let card_game_icon =
                motion::icon::moving_icon(card_icon_key.clone(), IconName::Gamepad2, px(18.0), cx);

            let card_el = h_flex()
                .id(SharedString::from(format!("home-card-{game_id}")))
                .relative()
                .when_some(card_focus, |this, handle| this.track_focus(&handle))
                .role(Role::Button)
                .aria_label(card_aria_label)
                .w_full()
                .min_h(px(72.0))
                .px(px(16.0))
                .py(px(14.0))
                .gap(px(16.0))
                .items_center()
                .justify_between()
                .rounded(theme::RADIUS_CARD)
                .bg(layer)
                .border_1()
                .border_color(p.stroke)
                .cursor_pointer()
                .hover(move |s| s.bg(layer_strong).border_color(stroke_strong))
                .active(move |s| s.bg(layer))
                .focus_visible(move |s| s.shadow(controls::focus_ring(accent)))
                .on_click(move |event, window, cx| {
                    if matches!(event, ClickEvent::Keyboard(_))
                        && !card_focus_click
                            .as_ref()
                            .is_some_and(|handle| handle.is_focused(window))
                    {
                        return;
                    }
                    let gid = nav_id.clone();
                    card_view.update(cx, |this, cx| {
                        this.select_game(gid, window, cx);
                    });
                })
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(14.0))
                        .items_center()
                        .child(
                            div()
                                .size(px(36.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(theme::RADIUS_CONTROL)
                                .bg(p.layer_strong)
                                .border_1()
                                .border_color(p.stroke)
                                .text_color(p.ink)
                                .child(card_game_icon),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.0))
                                .child(
                                    h_flex()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(14.0))
                                                .font_weight(theme::LABEL_WEIGHT)
                                                .text_color(p.ink)
                                                .child(card.name),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(if card.enabled > 0 {
                                                    p.muted
                                                } else {
                                                    p.faint
                                                })
                                                .font_features(theme::tabular())
                                                .child(enabled_label),
                                        )
                                        .when(card.updates > 0, |this| {
                                            this.child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded(theme::RADIUS_CONTROL)
                                                    .bg(p.badge_warning_bg)
                                                    .text_size(px(11.0))
                                                    .font_weight(theme::LABEL_WEIGHT)
                                                    .text_color(p.badge_warning_fg)
                                                    .font_features(theme::tabular())
                                                    .child(update_label),
                                            )
                                        })
                                        .when(card.busy, |this| {
                                            this.child(controls::spinner(
                                                SharedString::from(format!(
                                                    "home-busy-spin-{game_id}"
                                                )),
                                                12.0,
                                                p.accent,
                                            ))
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            Icon::new(folder_icon)
                                                .size(px(12.0))
                                                .flex_shrink_0()
                                                .text_color(folder_color),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_family.clone())
                                                .text_size(px(12.0))
                                                .text_color(if card.path.is_some() {
                                                    p.muted
                                                } else {
                                                    p.faint
                                                })
                                                .child(folder_label),
                                        ),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(10.0))
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            div()
                                .id(SharedString::from(format!("home-play-wrap-{game_id}")))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    controls::button_motion(
                                        SharedString::from(format!("home-play-{game_id}")),
                                        "Play",
                                        Some(IconName::Play),
                                        SharedString::from(format!("home-play-{game_id}")),
                                        Tone::Accent,
                                        card.launching,
                                        play_disabled,
                                        &p,
                                    )
                                    .tooltip(move |window, cx| {
                                        controls::tooltip(play_tip.clone(), window, cx)
                                    })
                                    .on_click(
                                        move |_, _, cx| {
                                            cx.stop_propagation();
                                            let gid = play_gid.clone();
                                            play_view.update(cx, |this, cx| {
                                                this.launch_game(gid, cx);
                                            });
                                        },
                                    ),
                                ),
                        )
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(p.muted),
                        ),
                )
                .child(motion::icon::icon_probe(card_icon_key));
            let key_view = ctx_view.clone();
            let key_gid = ctx_gid.clone();
            let card_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
            let card_bounds_action = Rc::clone(&card_bounds);
            let card_el = card_el
                .on_action(move |_: &OpenContextMenu, window, cx| {
                    let anchor = card_bounds_action
                        .get()
                        .map(|bounds| {
                            point(
                                bounds.origin.x + px(24.0).min(bounds.size.width * 0.5),
                                bounds.origin.y + bounds.size.height * 0.5,
                            )
                        })
                        .unwrap_or_else(|| point(px(24.0), px(24.0)));
                    let items =
                        game_header::build_game_context_menu(key_view.clone(), key_gid.clone(), cx);
                    key_view.update(cx, |this, cx| {
                        this.open_keyboard_context_menu(anchor, items, window, cx);
                    });
                })
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    cx.stop_propagation();
                    let items =
                        game_header::build_game_context_menu(ctx_view.clone(), ctx_gid.clone(), cx);
                    ctx_view.update(cx, |this, cx| {
                        this.open_context_menu(event.position, items, window, cx);
                    });
                });
            home_cards_cue
                .apply_slide_fade(
                    card_el,
                    base_dur,
                    Duration::from_millis(motion::stagger_delay_ms(idx)),
                    motion::SLIDE_PX,
                    window,
                    cx,
                )
                .on_prepaint(move |bounds, _, _| {
                    card_bounds.set(Some(bounds));
                })
        })
        .collect();

    let is_empty = card_elements.is_empty();
    let header_summary = home_cards_cue.apply_slide_fade(
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(header_row)
            .when_some(error_banner, |this, banner| this.child(banner))
            .when_some(attention_banner, |this, banner| this.child(banner)),
        base_dur,
        Duration::ZERO,
        motion::SLIDE_PX,
        window,
        cx,
    );

    div()
        .id("home-scroll")
        .track_focus(pane_focus)
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_y_scrollbar()
        .child(
            v_flex()
                .w_full()
                .max_w(px(960.0))
                .mx_auto()
                .px(px(24.0))
                .pt(px(16.0))
                .pb(px(36.0))
                .gap(px(12.0))
                .child(header_summary)
                .when(is_empty, |this| {
                    this.child(
                        home_cards_cue.apply_slide_fade(
                            div()
                                .w_full()
                                .px(px(16.0))
                                .py(px(24.0))
                                .rounded(theme::RADIUS_CARD)
                                .bg(p.layer)
                                .border_1()
                                .border_color(p.stroke)
                                .text_size(px(13.0))
                                .text_color(p.faint)
                                .child(if catalog_loading {
                                    "Loading games…"
                                } else {
                                    "No games in catalog"
                                }),
                            base_dur,
                            Duration::ZERO,
                            motion::SLIDE_PX,
                            window,
                            cx,
                        ),
                    )
                })
                .when(!is_empty, |this| {
                    this.child(v_flex().w_full().gap(px(6.0)).children(card_elements))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rainstaller_core::{
        Catalog, CoreEngine, Game, GameDetect, InstalledMod, Mod, ModDownload, ModInstall,
        ModStatus,
    };
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn test_model() -> (AppModel, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rainstaller-ui-home-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let engine = CoreEngine::with_base_dir(dir.clone()).expect("engine");
        let mut model = AppModel::new(engine);
        model.apply_catalog(Catalog {
            schema_version: 2,
            catalog_id: "home".into(),
            catalog_name: "Home".into(),
            updated_at: String::new(),
            min_app_version: None,
            games: vec![Game {
                id: "gtfo".into(),
                name: "GTFO".into(),
                detect: GameDetect {
                    steam_app_id: Some(493520),
                    steam_folder_name: Some("GTFO".into()),
                    executable: "GTFO.exe".into(),
                },
            }],
            mods: vec![Mod {
                id: "m1".into(),
                game_id: "gtfo".into(),
                name: "Mod One".into(),
                summary: String::new(),
                description: None,
                author: None,
                version: "2.0.0".into(),
                role: Some("plugin".into()),
                tags: vec![],
                min_app_version: None,
                requires: vec![],
                conflicts: vec![],
                recommends: vec![],
                download: ModDownload {
                    urls: vec!["https://example.invalid/m1.zip".into()],
                    filename: "m1.zip".into(),
                    size_bytes: 1024,
                    sha256: "a".repeat(64),
                },
                install: ModInstall {
                    install_type: "archive".into(),
                    target_dir: "BepInEx".into(),
                    target_name: None,
                    archive_root: None,
                    strip_components: 0,
                    exclude: vec![],
                    preserve_paths: vec![],
                },
                unsupported_strategy: false,
                requires_app_update: false,
            }],
        });
        (model, dir)
    }

    #[test]
    fn format_enabled_count_formats_zero_and_nonzero_without_total() {
        assert_eq!(format_enabled_count(0), "No mods enabled");
        assert_eq!(format_enabled_count(1), "1 enabled");
        assert_eq!(format_enabled_count(7), "7 enabled");
        for n in [0, 1, 7] {
            assert!(!format_enabled_count(n).contains('/'));
        }
    }

    #[test]
    fn home_attention_hidden_when_healthy_and_shown_on_missing_folder_or_updates() {
        let (mut model, dir) = test_model();

        // Unconfigured (never set) game with no updates -> healthy (hidden banner).
        let attn = compute_home_attention(&model);
        assert!(!attn.needs_attention());
        assert_eq!(attn.summary(), None);

        // Verified game with no updates -> healthy (hidden banner).
        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
                detected: None,
                override_verified: true,
                config_dir: None,
            },
        );
        assert!(!compute_home_attention(&model).needs_attention());

        // Missing configured override folder -> attention banner shown.
        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Missing\GTFO")),
                detected: None,
                override_verified: false,
                config_dir: None,
            },
        );
        let attn = compute_home_attention(&model);
        assert!(attn.needs_attention());
        assert_eq!(attn.missing_folder_games, vec!["GTFO"]);
        assert_eq!(attn.summary().as_deref(), Some("1 game folder missing"));

        // Deployed folder gone -> attention banner shown.
        model.game_folders.remove("gtfo");
        let mut gs = GameState {
            deployed_root: Some(PathBuf::from(r"D:\Gone\GTFO")),
            ..GameState::default()
        };
        model.set_game_state("gtfo".into(), gs.clone());
        assert!(compute_home_attention(&model).needs_attention());

        // Verified folder + pending update -> attention banner shown.
        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Games\GTFO")),
                detected: None,
                override_verified: true,
                config_dir: None,
            },
        );
        gs.mods.insert(
            "m1".into(),
            InstalledMod {
                id: "m1".into(),
                game_id: "gtfo".into(),
                name: "Mod One".into(),
                version: "1.0.0".into(),
                role: "plugin".into(),
                enabled: true,
                status: ModStatus::Ok,
                requires: vec![],
                conflicts: vec![],
                installed_at: String::new(),
                updated_at: String::new(),
                files: vec![],
            },
        );
        model.set_game_state("gtfo".into(), gs);
        let attn = compute_home_attention(&model);
        assert!(attn.needs_attention());
        assert_eq!(attn.pending_update_count, 1);
        assert_eq!(attn.first_update_game_id.as_deref(), Some("gtfo"));
        assert_eq!(attn.summary().as_deref(), Some("1 mod update available"));

        // Both missing folder and pending update -> combined summary.
        model.game_folders.insert(
            "gtfo".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Missing\GTFO")),
                detected: None,
                override_verified: false,
                config_dir: None,
            },
        );
        let attn = compute_home_attention(&model);
        assert_eq!(
            attn.summary().as_deref(),
            Some("1 game folder missing · 1 mod update available")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn attention_banner_route_picks_first_update_game_with_updates_filter_and_first_missing_folder_game()
     {
        let (mut model, dir) = test_model();
        // Add a second game so routing must select the specific affected game, not just games[0].
        if let Some(cat) = model.catalog_mut() {
            cat.games.push(Game {
                id: "ror2".into(),
                name: "Risk of Rain 2".into(),
                detect: GameDetect {
                    steam_app_id: Some(632360),
                    steam_folder_name: Some("Risk of Rain 2".into()),
                    executable: "Risk of Rain 2.exe".into(),
                },
            });
            cat.mods.push(Mod {
                id: "r1".into(),
                game_id: "ror2".into(),
                name: "RoR2 Mod".into(),
                summary: String::new(),
                description: None,
                author: None,
                version: "2.0.0".into(),
                role: Some("plugin".into()),
                tags: vec![],
                min_app_version: None,
                requires: vec![],
                conflicts: vec![],
                recommends: vec![],
                download: ModDownload {
                    urls: vec!["https://example.invalid/r1.zip".into()],
                    filename: "r1.zip".into(),
                    size_bytes: 1024,
                    sha256: "b".repeat(64),
                },
                install: ModInstall {
                    install_type: "archive".into(),
                    target_dir: "BepInEx".into(),
                    target_name: None,
                    archive_root: None,
                    strip_components: 0,
                    exclude: vec![],
                    preserve_paths: vec![],
                },
                unsupported_strategy: false,
                requires_app_update: false,
            });
        }

        // Healthy -> no route.
        for gid in ["gtfo", "ror2"] {
            model.game_folders.insert(
                gid.into(),
                GameFolderInfo {
                    override_path: Some(PathBuf::from(format!(r"D:\Games\{gid}"))),
                    detected: None,
                    override_verified: true,
                    config_dir: None,
                },
            );
        }
        assert_eq!(compute_home_attention(&model).primary_route(), None);

        // Only ror2 has an update -> Review updates routes to ror2 with ModFilter::Updates.
        let mut ror2_gs = GameState::default();
        ror2_gs.mods.insert(
            "r1".into(),
            InstalledMod {
                id: "r1".into(),
                game_id: "ror2".into(),
                name: "RoR2 Mod".into(),
                version: "1.0.0".into(),
                role: "plugin".into(),
                enabled: true,
                status: ModStatus::Ok,
                requires: vec![],
                conflicts: vec![],
                installed_at: String::new(),
                updated_at: String::new(),
                files: vec![],
            },
        );
        model.set_game_state("ror2".into(), ror2_gs);
        assert_eq!(
            compute_home_attention(&model).primary_route(),
            Some(HomeAttentionRoute {
                label: "Review updates",
                game_id: "ror2".into(),
                filter: crate::state::ModFilter::Updates,
            })
        );

        // Missing folder on ror2 takes priority -> Fix folders routes directly to ror2 (ModFilter::All).
        model.game_folders.insert(
            "ror2".into(),
            GameFolderInfo {
                override_path: Some(PathBuf::from(r"D:\Missing\ror2")),
                detected: None,
                override_verified: false,
                config_dir: None,
            },
        );
        assert_eq!(
            compute_home_attention(&model).primary_route(),
            Some(HomeAttentionRoute {
                label: "Fix folders",
                game_id: "ror2".into(),
                filter: crate::state::ModFilter::All,
            })
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_card_focus_handles_inserts_preserves_and_prunes_keys() {
        let mut handles: HashMap<String, usize> = HashMap::new();
        let next_id = std::cell::Cell::new(1usize);
        let mut alloc = || {
            let id = next_id.get();
            next_id.set(id + 1);
            id
        };

        let initial = vec!["ror2".to_string(), "valheim".to_string()];
        reconcile_card_focus_handles(&mut handles, &initial, &mut alloc);
        assert_eq!(handles.len(), 2);
        let ror2_handle = handles["ror2"];
        let valheim_handle = handles["valheim"];

        // Reordering and adding a new game preserves existing handles without reallocation.
        let updated = vec![
            "valheim".to_string(),
            "ror2".to_string(),
            "hades2".to_string(),
            "ror2".to_string(),
        ];
        reconcile_card_focus_handles(&mut handles, &updated, &mut alloc);
        assert_eq!(handles.len(), 3);
        assert_eq!(handles["ror2"], ror2_handle);
        assert_eq!(handles["valheim"], valheim_handle);
        assert_eq!(next_id.get(), 4);

        // Removing a game prunes its handle while keeping remaining handles intact.
        let pruned = vec!["hades2".to_string()];
        reconcile_card_focus_handles(&mut handles, &pruned, &mut alloc);
        assert_eq!(handles.len(), 1);
        assert!(handles.contains_key("hades2"));
        assert!(!handles.contains_key("ror2"));
        assert!(!handles.contains_key("valheim"));
    }
}
