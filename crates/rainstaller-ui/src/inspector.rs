use std::collections::HashMap;

use gpui_kit::{
    App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _,
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size,
        button::{Button, ButtonVariants as _},
        h_flex,
        progress::Progress,
        scroll::ScrollableElement as _,
        switch::Switch,
        v_flex,
    },
    div, prelude::FluentBuilder as _, px,
};
use rainstaller_core::ModStatus;

use crate::{
    mod_list,
    state::{self, AppModel, MergedModItem, OpsModel},
    theme,
    window::RainstallerWindow,
};

pub const INSPECTOR_WIDTH: Pixels = px(360.0);

pub fn render_inspector(
    view: Entity<RainstallerWindow>,
    app: &AppModel,
    ops: &OpsModel,
    files_open: bool,
    cx: &App,
) -> Option<impl IntoElement> {
    if !app.inspector_open {
        return None;
    }
    let item = app.selected_mod()?;
    let palette = theme::shell_palette(cx);
    let fg = cx.theme().foreground;
    let muted_fg = cx.theme().muted_foreground;
    let primary = cx.theme().primary;
    let success = cx.theme().success;
    let warning = cx.theme().warning;
    let danger = cx.theme().danger;
    let border_color = cx.theme().border;
    let radius = cx.theme().radius;
    let mono_family = cx.theme().mono_font_family.clone();
    let hover_bg = palette.row_hover_bg;

    let op = ops.op_for_game(&item.game_id, &item.id);
    let is_busy = op.is_some();
    let has_progress = op.is_some_and(|op| op.progress.is_some());
    let is_downloading =
        has_progress || op.is_some_and(|op| op.stage.eq_ignore_ascii_case("downloading"));
    let is_installed = item.installed.is_some();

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

    let close_view = view.clone();
    let switch_view = view.clone();
    let switch_gid = item.game_id.clone();
    let switch_mid = item.id.clone();
    let action_btn =
        mod_list::render_contextual_action(view.clone(), &item, is_busy, is_downloading, "insp");

    let about_text = if let Some(desc) = item.description.as_deref().filter(|s| !s.trim().is_empty())
    {
        desc.to_string()
    } else if !item.summary.trim().is_empty() {
        item.summary.clone()
    } else if item.unlisted {
        "Removed from catalog. Managed locally using its stored payload and manifest.".to_string()
    } else {
        "No description provided.".to_string()
    };

    let dep_lookup: HashMap<String, MergedModItem> = if item.requires.is_empty() {
        HashMap::new()
    } else {
        app.merged_mods(&item.game_id)
            .into_iter()
            .map(|m| (m.id.clone(), m))
            .collect()
    };

    let files = item
        .installed
        .as_ref()
        .map(|i| i.files.as_slice())
        .unwrap_or(&[]);
    let verify_result = app.verify_result(&item.game_id, &item.id);
    let files_toggle_view = view.clone();

    let header = v_flex()
        .flex_shrink_0()
        .px_4()
        .py_3()
        .gap_2()
        .border_b_1()
        .border_color(border_color)
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_base()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(item.name.clone()),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .flex_wrap()
                                .when_some(
                                    item.author.as_deref().filter(|a| !a.trim().is_empty()),
                                    |this, author| {
                                        this.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted_fg)
                                                .child(author.to_string()),
                                        )
                                    },
                                )
                                .child(
                                    div()
                                        .font_family(mono_family.clone())
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(version_line),
                                ),
                        ),
                )
                .child(
                    Button::new("close-inspector")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip("Close inspector (Esc)")
                        .on_click(move |_, _, cx| {
                            close_view.update(cx, |this, cx| {
                                this.close_inspector(cx);
                            });
                        }),
                ),
        )
        .child(
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .when_some(mod_list::role_label(item.role.as_deref()), |this, label| {
                    this.child(mod_list::pill(
                        label,
                        palette.badge_neutral_bg,
                        palette.badge_neutral_fg,
                        cx,
                    ))
                })
                .when(is_installed && item.status == ModStatus::Ok, |this| {
                    if item.enabled {
                        this.child(mod_list::pill(
                            "Enabled",
                            palette.badge_success_bg,
                            palette.badge_success_fg,
                            cx,
                        ))
                    } else {
                        this.child(mod_list::pill(
                            "Disabled",
                            palette.badge_neutral_bg,
                            palette.badge_neutral_fg,
                            cx,
                        ))
                    }
                })
                .when(is_installed && item.status == ModStatus::Drifted, |this| {
                    this.child(mod_list::pill(
                        "Drifted",
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                })
                .when(
                    is_installed && item.status == ModStatus::MissingPayload,
                    |this| {
                        this.child(mod_list::pill(
                            "Missing payload",
                            palette.badge_danger_bg,
                            palette.badge_danger_fg,
                            cx,
                        ))
                    },
                )
                .when(item.unlisted, |this| {
                    this.child(mod_list::pill(
                        "Unlisted",
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                })
                .when(item.unsupported_strategy, |this| {
                    this.child(mod_list::pill(
                        "Unsupported",
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        cx,
                    ))
                }),
        );

    let actions_section = v_flex()
        .px_4()
        .py_3()
        .gap_2p5()
        .border_b_1()
        .border_color(border_color)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(if is_installed {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Switch::new(SharedString::from(format!("insp-sw-{}", item.id)))
                                .checked(item.enabled)
                                .color(primary)
                                .disabled(is_busy || (item.unsupported_strategy && !item.enabled))
                                .accessibility_label(format!("Toggle {}", item.name))
                                .on_change(move |checked, _, cx| {
                                    let gid = switch_gid.clone();
                                    let mid = switch_mid.clone();
                                    let enable = *checked;
                                    switch_view.update(cx, |this, cx| {
                                        this.toggle_mod(gid, mid, enable, false, cx);
                                    });
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(if item.enabled { "Enabled" } else { "Disabled" }),
                        )
                        .into_any_element()
                } else {
                    div()
                        .text_sm()
                        .text_color(muted_fg)
                        .child("Not installed")
                        .into_any_element()
                })
                .when_some(action_btn, |this, btn| this.child(btn)),
        )
        .when_some(op, |this, op| {
            this.child(
                v_flex()
                    .gap_1p5()
                    .child(
                        Progress::new(SharedString::from(format!("insp-prog-{}", item.id)))
                            .with_size(Size::XSmall)
                            .color(primary)
                            .value(op.percent as f32)
                            .loading(!has_progress),
                    )
                    .child(
                        div()
                            .font_family(mono_family.clone())
                            .text_xs()
                            .text_color(primary)
                            .child(mod_list::op_readout(op)),
                    ),
            )
        });

    let has_deps = !item.requires.is_empty();
    let about_section = v_flex()
        .px_4()
        .py_3()
        .gap_2()
        .when(has_deps || is_installed, |this| {
            this.border_b_1().border_color(border_color)
        })
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted_fg)
                .child("About"),
        )
        .child(div().text_sm().text_color(fg).child(about_text))
        .when(!item.tags.is_empty(), |this| {
            this.child(h_flex().gap_1p5().flex_wrap().children(item.tags.iter().map(
                |tag| {
                    mod_list::pill(
                        tag.clone(),
                        palette.badge_neutral_bg,
                        palette.badge_neutral_fg,
                        cx,
                    )
                },
            )))
        });

    let deps_section = (!item.requires.is_empty()).then(|| {
        v_flex()
            .px_4()
            .py_3()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_fg)
                    .child("Dependencies"),
            )
            .child(v_flex().gap_1().children(item.requires.iter().map(|dep_id| {
                let resolved = dep_lookup.get(dep_id);
                let (dep_name, dep_status, dot_color, clickable) = match resolved {
                    Some(m) if m.enabled => (m.name.clone(), "Enabled", success, true),
                    Some(m) if m.installed.is_some() => (m.name.clone(), "Disabled", warning, true),
                    Some(m) => (m.name.clone(), "Not installed", muted_fg, true),
                    None => (dep_id.clone(), "Not in catalog", muted_fg, false),
                };
                let dep_view = view.clone();
                let target_id = dep_id.clone();

                let mut row = h_flex()
                    .id(SharedString::from(format!("insp-dep-{}-{}", item.id, dep_id)))
                    .w_full()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .rounded(radius)
                    .bg(palette.surface_subtle)
                    .border_1()
                    .border_color(border_color);

                if clickable {
                    row = row
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover_bg))
                        .on_click(move |_, _, cx| {
                            let target_id = target_id.clone();
                            dep_view.update(cx, |this, cx| {
                                this.select_mod(target_id, cx);
                            });
                        });
                }

                row.child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(div().size_2().rounded_full().flex_shrink_0().bg(dot_color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(dep_name),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .flex_shrink_0()
                        .child(div().text_xs().text_color(muted_fg).child(dep_status))
                        .when(clickable, |this| {
                            this.child(
                                Icon::new(IconName::ChevronRight)
                                    .xsmall()
                                    .text_color(muted_fg),
                            )
                        }),
                )
            })))
    });

    let files_section = is_installed.then(|| {
        v_flex()
            .px_4()
            .py_3()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .child(
                h_flex()
                    .id(SharedString::from(format!("insp-files-toggle-{}", item.id)))
                    .w_full()
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        files_toggle_view.update(cx, |this, cx| {
                            this.toggle_inspector_files(cx);
                        });
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(muted_fg)
                                    .child("Deployed Files"),
                            )
                            .child(mod_list::mono_pill(
                                files.len().to_string(),
                                palette.badge_neutral_bg,
                                palette.badge_neutral_fg,
                                cx,
                            )),
                    )
                    .child(
                        Icon::new(if files_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .text_color(muted_fg),
                    ),
            )
            .when(files_open, |this| {
                if files.is_empty() {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("No deployed file entries recorded."),
                    )
                } else {
                    this.child(v_flex().gap_1p5().children(files.iter().map(|file| {
                        v_flex()
                            .gap_1()
                            .px_2()
                            .py_1p5()
                            .rounded(radius)
                            .bg(palette.surface_subtle)
                            .border_1()
                            .border_color(border_color)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_start()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_family.clone())
                                            .text_xs()
                                            .text_color(fg)
                                            .child(file.rel_path.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(mono_family.clone())
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(state::format_bytes(file.size)),
                                    ),
                            )
                            .when(
                                file.backed_up || file.preserve || file.preserved_on_disable,
                                |this| {
                                    this.child(
                                        h_flex()
                                            .gap_1()
                                            .flex_wrap()
                                            .when(file.backed_up, |this| {
                                                this.child(mod_list::pill(
                                                    "Backup",
                                                    palette.badge_neutral_bg,
                                                    palette.badge_neutral_fg,
                                                    cx,
                                                ))
                                            })
                                            .when(file.preserve, |this| {
                                                this.child(mod_list::pill(
                                                    "Preserved",
                                                    palette.badge_neutral_bg,
                                                    palette.badge_neutral_fg,
                                                    cx,
                                                ))
                                            })
                                            .when(file.preserved_on_disable, |this| {
                                                this.child(mod_list::pill(
                                                    "Kept on disable",
                                                    palette.badge_warning_bg,
                                                    palette.badge_warning_fg,
                                                    cx,
                                                ))
                                            }),
                                    )
                                },
                            )
                    })))
                }
            })
    });

    let maintenance_section = is_installed.then(|| {
        let verify_view = view.clone();
        let repair_view = view.clone();
        let uninstall_view = view;
        let verify_gid = item.game_id.clone();
        let verify_mid = item.id.clone();
        let repair_gid = item.game_id.clone();
        let repair_mid = item.id.clone();
        let uninstall_gid = item.game_id.clone();
        let uninstall_mid = item.id.clone();

        v_flex()
            .px_4()
            .py_3()
            .gap_2p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_fg)
                    .child("Maintenance"),
            )
            .when_some(verify_result, |this, res| {
                let all_ok = res.ok && !res.missing_payload;
                let has_severe =
                    res.missing_payload || !res.missing.is_empty() || !res.corrupted.is_empty();
                let (box_bg, box_fg, icon) = if all_ok {
                    (
                        palette.badge_success_bg,
                        palette.badge_success_fg,
                        IconName::CircleCheck,
                    )
                } else if has_severe {
                    (
                        palette.badge_danger_bg,
                        palette.badge_danger_fg,
                        IconName::CircleAlert,
                    )
                } else {
                    (
                        palette.badge_warning_bg,
                        palette.badge_warning_fg,
                        IconName::TriangleAlert,
                    )
                };

                this.child(
                    v_flex()
                        .gap_1p5()
                        .p_2p5()
                        .rounded(radius)
                        .bg(box_bg)
                        .border_1()
                        .border_color(border_color)
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(Icon::new(icon).xsmall().text_color(box_fg))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(box_fg)
                                        .child(if all_ok {
                                            "All deployed files verified"
                                        } else {
                                            "Integrity issues detected"
                                        }),
                                ),
                        )
                        .when(res.missing_payload, |this| {
                            this.child(
                                div()
                                    .font_family(mono_family.clone())
                                    .text_xs()
                                    .text_color(danger)
                                    .child("Disabled payload missing from .rainstaller/disabled/"),
                            )
                        })
                        .when(!res.missing.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Missing files",
                                &res.missing,
                                box_fg,
                                &mono_family,
                            ))
                        })
                        .when(!res.corrupted.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Corrupted files",
                                &res.corrupted,
                                box_fg,
                                &mono_family,
                            ))
                        })
                        .when(!res.modified_configs.is_empty(), |this| {
                            this.child(render_issue_list(
                                "Modified configs",
                                &res.modified_configs,
                                if all_ok { warning } else { box_fg },
                                &mono_family,
                            ))
                        }),
                )
            })
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        Button::new(SharedString::from(format!("insp-verify-{}", item.id)))
                            .outline()
                            .small()
                            .w_full()
                            .justify_start()
                            .icon(IconName::ShieldCheck)
                            .label("Verify integrity")
                            .disabled(is_busy)
                            .on_click(move |_, _, cx| {
                                let gid = verify_gid.clone();
                                let mid = verify_mid.clone();
                                verify_view.update(cx, |this, cx| {
                                    this.verify_mod(gid, mid, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("insp-maint-repair-{}", item.id)))
                            .outline()
                            .small()
                            .w_full()
                            .justify_start()
                            .icon(IconName::Wrench)
                            .label("Repair")
                            .disabled(is_busy)
                            .on_click(move |_, _, cx| {
                                let gid = repair_gid.clone();
                                let mid = repair_mid.clone();
                                repair_view.update(cx, |this, cx| {
                                    this.repair_mod(gid, mid, cx);
                                });
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("insp-uninstall-{}", item.id)))
                            .danger()
                            .small()
                            .w_full()
                            .justify_start()
                            .icon(IconName::Trash)
                            .label("Uninstall…")
                            .disabled(is_busy)
                            .on_click(move |_, _, cx| {
                                let gid = uninstall_gid.clone();
                                let mid = uninstall_mid.clone();
                                uninstall_view.update(cx, |this, cx| {
                                    this.request_uninstall_mod(gid, mid, cx);
                                });
                            }),
                    ),
            )
    });

    Some(
        v_flex()
            .w(INSPECTOR_WIDTH)
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .border_l_1()
            .border_color(border_color)
            .bg(palette.sheet_bg)
            .child(header)
            .child(
                v_flex()
                    .id("inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(actions_section)
                    .child(about_section)
                    .when_some(deps_section, |this, el| this.child(el))
                    .when_some(files_section, |this, el| this.child(el))
                    .when_some(maintenance_section, |this, el| this.child(el)),
            ),
    )
}

fn render_issue_list(
    heading: &str,
    items: &[String],
    heading_color: gpui_kit::Hsla,
    mono_family: &SharedString,
) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(heading_color)
                .child(format!("{heading} ({})", items.len())),
        )
        .children(items.iter().map(|path| {
            div()
                .min_w_0()
                .truncate()
                .font_family(mono_family.clone())
                .text_xs()
                .text_color(heading_color)
                .child(path.clone())
        }))
}
