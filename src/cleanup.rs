use crate::config::AppConfig;
use crate::controls::ControlsPane;
use crate::lang::LangManager;
use crate::skip::{self, ScopeTag, SkipManager};
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, bg_dark,
    bg_panel, border_inactive, text_main, text_muted,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Key, RichText, Stroke, Vec2};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

static CLEANUP_OPEN: AtomicBool = AtomicBool::new(false);

pub fn is_open() -> bool {
    CLEANUP_OPEN.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CleanupTab {
    Timestamps,
    AutoChapters,
    SkipZones,
}

#[derive(Default)]
struct SelState {
    selected: HashSet<String>,
    anchor: Option<usize>,
}

impl SelState {
    fn retain_valid(&mut self, valid_ids: &[String]) {
        let valid_set: HashSet<&str> = valid_ids.iter().map(String::as_str).collect();
        self.selected.retain(|k| valid_set.contains(k.as_str()));
        if let Some(a) = self.anchor
            && a >= valid_ids.len()
        {
            self.anchor = None;
        }
    }

    fn apply_click(&mut self, idx: usize, ids: &[String], ctrl: bool, shift: bool) {
        let Some(id) = ids.get(idx) else {
            return;
        };
        if shift {
            let start = self.anchor.unwrap_or(idx).min(ids.len().saturating_sub(1));
            let (lo, hi) = if start <= idx {
                (start, idx)
            } else {
                (idx, start)
            };
            if !ctrl {
                self.selected.clear();
            }
            for item in &ids[lo..=hi] {
                self.selected.insert(item.clone());
            }
        } else if ctrl {
            if !self.selected.remove(id) {
                self.selected.insert(id.clone());
            }
            self.anchor = Some(idx);
        } else {
            self.selected.clear();
            self.selected.insert(id.clone());
            self.anchor = Some(idx);
        }
    }

    fn select_all(&mut self, ids: &[String]) {
        self.selected = ids.iter().cloned().collect();
        if !ids.is_empty() {
            self.anchor = Some(0);
        }
    }

    fn clear(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }
}

struct CleanupRow {
    id: String,
    scope: Option<ScopeTag>,
    raw_key: String,
    title: String,
    subtitle: String,
    meta: String,
    missing: bool,
    sim_key: String,
}

fn rule_row_id(scope: ScopeTag, key: &str) -> String {
    format!("{}:{}", scope.as_str(), key)
}

fn split_title_dir(path_str: &str) -> (String, String) {
    let p = Path::new(path_str);
    let title = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path_str.to_string());
    let dir = p
        .parent()
        .map(|d| d.to_string_lossy().to_string())
        .unwrap_or_default();
    (title, dir)
}

fn skip_similar_key(scope: ScopeTag, key: &str) -> String {
    match scope {
        ScopeTag::Similar => key
            .trim_end_matches(['*', '?'])
            .trim()
            .to_lowercase(),
        ScopeTag::File | ScopeTag::Folder => skip::similar_group_key(Path::new(key)),
    }
}

pub struct CleanupWindow {
    pub open: bool,
    tab: CleanupTab,
    ts_sel: SelState,
    auto_sel: SelState,
    skip_sel: SelState,
    confirm_clear: bool,
}

impl CleanupWindow {
    pub fn new() -> Self {
        Self {
            open: false,
            tab: CleanupTab::Timestamps,
            ts_sel: SelState::default(),
            auto_sel: SelState::default(),
            skip_sel: SelState::default(),
            confirm_clear: false,
        }
    }

    fn active_sel_mut(&mut self) -> &mut SelState {
        match self.tab {
            CleanupTab::Timestamps => &mut self.ts_sel,
            CleanupTab::AutoChapters => &mut self.auto_sel,
            CleanupTab::SkipZones => &mut self.skip_sel,
        }
    }

    fn build_rows(
        tab: CleanupTab,
        config: &AppConfig,
        skip: &SkipManager,
        lang: &LangManager,
    ) -> Vec<CleanupRow> {
        match tab {
            CleanupTab::Timestamps => {
                let mut keys: Vec<&String> = config.timestamps.keys().collect();
                keys.sort();
                keys.into_iter()
                    .map(|k| {
                        let ts = config.timestamps[k];
                        let (title, dir) = split_title_dir(k);
                        let meta = if ts.duration > 0.5 {
                            format!(
                                "{} / {}",
                                ControlsPane::format_time(ts.pos),
                                ControlsPane::format_time(ts.duration)
                            )
                        } else {
                            ControlsPane::format_time(ts.pos)
                        };
                        CleanupRow {
                            id: k.clone(),
                            scope: None,
                            raw_key: k.clone(),
                            title,
                            subtitle: dir,
                            meta,
                            missing: !Path::new(k).exists(),
                            sim_key: skip::similar_group_key(Path::new(k)),
                        }
                    })
                    .collect()
            }
            CleanupTab::AutoChapters => skip
                .detected_entries()
                .into_iter()
                .map(|entry| {
                    let (title, dir) = split_title_dir(&entry.file_key);
                    let ranges_txt: Vec<String> = entry
                        .ranges
                        .iter()
                        .map(|&(_, ds, len)| {
                            format!(
                                "{}-{}",
                                ControlsPane::format_time(ds),
                                ControlsPane::format_time(ds + len)
                            )
                        })
                        .collect();
                    let meta = format!(
                        "{} • {}",
                        lang.entry("{} zones")
                            .label
                            .replace("{}", &entry.ranges.len().to_string()),
                        ranges_txt.join(", ")
                    );
                    CleanupRow {
                        id: entry.file_key.clone(),
                        scope: None,
                        raw_key: entry.file_key.clone(),
                        title,
                        subtitle: dir,
                        meta,
                        missing: !Path::new(&entry.file_key).exists(),
                        sim_key: skip::similar_group_key(Path::new(&entry.file_key)),
                    }
                })
                .collect(),
            CleanupTab::SkipZones => skip
                .rule_entries()
                .into_iter()
                .map(|entry| {
                    let (title, subtitle, missing) = match entry.scope {
                        ScopeTag::Similar => {
                            (entry.key.clone(), lang.entry("Series pattern").label, false)
                        }
                        ScopeTag::File => {
                            let (t, d) = split_title_dir(&entry.key);
                            (t, d, !Path::new(&entry.key).exists())
                        }
                        ScopeTag::Folder => {
                            let (t, d) = split_title_dir(&entry.key);
                            (t, d, !Path::new(&entry.key).is_dir())
                        }
                    };
                    let zones_str = lang
                        .entry("{} zones")
                        .label
                        .replace("{}", &entry.range_count.to_string());
                    let meta = if entry.has_sig {
                        format!("{} • {}", zones_str, lang.entry("Signature").label)
                    } else {
                        zones_str
                    };
                    CleanupRow {
                        id: rule_row_id(entry.scope, &entry.key),
                        scope: Some(entry.scope),
                        raw_key: entry.key.clone(),
                        title,
                        subtitle,
                        meta,
                        missing,
                        sim_key: skip_similar_key(entry.scope, &entry.key),
                    }
                })
                .collect(),
        }
    }

    /// Draws the Cleanup modal when open. Returns `true` if any saved data was modified.
    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        host_rect: egui::Rect,
        config: &mut AppConfig,
        skip: &mut SkipManager,
        lang: &LangManager,
    ) -> bool {
        CLEANUP_OPEN.store(self.open, Ordering::Relaxed);
        if !self.open {
            self.confirm_clear = false;
            return false;
        }

        let mut modified = false;
        let mut close_req = false;

        let ts_count = config.timestamps.len();
        let auto_count = skip.detected_entries().len();
        let skip_count = skip.rule_entries().len();

        let rows = Self::build_rows(self.tab, config, skip, lang);
        let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        self.active_sel_mut().retain_valid(&ids);

        // Ctrl+A selects all rows on the active tab
        if ctx.input(|i| {
            (i.modifiers.ctrl || i.modifiers.command)
                && !i.modifiers.alt
                && i.key_pressed(Key::A)
        }) {
            self.active_sel_mut().select_all(&ids);
        }

        // Compute counts for action buttons
        let missing_ids: Vec<String> = rows
            .iter()
            .filter(|r| r.missing)
            .map(|r| r.id.clone())
            .collect();

        let selected_count = match self.tab {
            CleanupTab::Timestamps => self.ts_sel.selected.len(),
            CleanupTab::AutoChapters => self.auto_sel.selected.len(),
            CleanupTab::SkipZones => self.skip_sel.selected.len(),
        };

        let selected_sim_keys: HashSet<String> = {
            let sel = match self.tab {
                CleanupTab::Timestamps => &self.ts_sel.selected,
                CleanupTab::AutoChapters => &self.auto_sel.selected,
                CleanupTab::SkipZones => &self.skip_sel.selected,
            };
            rows.iter()
                .filter(|r| sel.contains(&r.id) && !r.sim_key.is_empty())
                .map(|r| r.sim_key.clone())
                .collect()
        };
        let similar_ids: Vec<String> = rows
            .iter()
            .filter(|r| !r.sim_key.is_empty() && selected_sim_keys.contains(&r.sim_key))
            .map(|r| r.id.clone())
            .collect();

        let mut delete_ids: Option<Vec<String>> = None;
        let mut do_clear_all = false;

        let modal = egui::Modal::new(egui::Id::unique("cleanup_modal"))
            .backdrop_color(Color32::from_black_alpha(180))
            .frame(
                egui::Frame::new()
                    .fill(bg_panel())
                    .stroke(Stroke::new(1.5, accent_cyan()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Vec2::new(18.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.set_width(680.0);
                ui.set_max_width(host_rect.width().max(380.0) - 48.0);

                // Header
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("🧹 {}", lang.entry("Cleanup").label))
                            .size(16.0)
                            .color(accent_cyan())
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(RichText::new(format!("✕ {}", lang.entry("Close").label)).size(11.5))
                            .clicked()
                        {
                            close_req = true;
                        }
                    });
                });

                ui.add_space(6.0);

                // Tabs
                ui.horizontal(|ui| {
                    let tabs = [
                        (
                            CleanupTab::Timestamps,
                            format!("{} ({})", lang.entry("Timestamps").label, ts_count),
                        ),
                        (
                            CleanupTab::AutoChapters,
                            format!("{} ({})", lang.entry("Auto-chapters").label, auto_count),
                        ),
                        (
                            CleanupTab::SkipZones,
                            format!("{} ({})", lang.entry("Skip zones").label, skip_count),
                        ),
                    ];
                    for (t, label) in tabs {
                        let active = self.tab == t;
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .size(12.0)
                                .color(if active { bg_dark() } else { text_main() })
                                .strong(),
                        )
                        .fill(if active { accent_purple() } else { bg_card() })
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() && self.tab != t {
                            self.tab = t;
                            self.confirm_clear = false;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // List area
                let list_h = (host_rect.height() * 0.48).clamp(200.0, 420.0);
                let ctrl_held = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
                let shift_held = ui.input(|i| i.modifiers.shift);
                let mut clicked_row: Option<usize> = None;

                egui::Frame::new()
                    .fill(bg_dark())
                    .stroke(Stroke::new(1.0, border_inactive()))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Vec2::new(6.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_height(list_h);
                        if rows.is_empty() {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    RichText::new(lang.entry("No saved entries").label)
                                        .size(12.5)
                                        .color(text_muted()),
                                );
                            });
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("cleanup_scroll_list")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for (idx, row) in rows.iter().enumerate() {
                                        let is_sel = match self.tab {
                                            CleanupTab::Timestamps => {
                                                self.ts_sel.selected.contains(&row.id)
                                            }
                                            CleanupTab::AutoChapters => {
                                                self.auto_sel.selected.contains(&row.id)
                                            }
                                            CleanupTab::SkipZones => {
                                                self.skip_sel.selected.contains(&row.id)
                                            }
                                        };
                                        let row_bg = if is_sel {
                                            accent_purple().linear_multiply(0.32)
                                        } else if idx % 2 == 1 {
                                            bg_card().linear_multiply(0.65)
                                        } else {
                                            Color32::TRANSPARENT
                                        };
                                        let row_stroke = if is_sel {
                                            Stroke::new(1.0, accent_purple())
                                        } else {
                                            Stroke::NONE
                                        };

                                        let resp = egui::Frame::new()
                                            .fill(row_bg)
                                            .stroke(row_stroke)
                                            .corner_radius(CornerRadius::same(4))
                                            .inner_margin(Vec2::new(8.0, 5.0))
                                            .show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    if let Some(sc) = row.scope {
                                                        let badge_col = match sc {
                                                            ScopeTag::Similar => accent_cyan(),
                                                            ScopeTag::File => accent_green(),
                                                            ScopeTag::Folder => accent_orange(),
                                                        };
                                                        ui.label(
                                                            RichText::new(format!("[{}]", sc.as_str()))
                                                                .size(10.0)
                                                                .monospace()
                                                                .color(badge_col)
                                                                .strong(),
                                                        );
                                                    }
                                                    ui.vertical(|ui| {
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                RichText::new(&row.title)
                                                                    .size(12.0)
                                                                    .color(if is_sel {
                                                                        Color32::WHITE
                                                                    } else {
                                                                        text_main()
                                                                    })
                                                                    .strong(),
                                                            );
                                                            if row.missing {
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "[{}]",
                                                                        lang.entry("Missing").label
                                                                    ))
                                                                    .size(10.0)
                                                                    .color(accent_red())
                                                                    .strong(),
                                                                );
                                                            }
                                                        });
                                                        if !row.subtitle.is_empty() {
                                                            ui.label(
                                                                RichText::new(&row.subtitle)
                                                                    .size(10.0)
                                                                    .color(text_muted()),
                                                            );
                                                        }
                                                    });
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(&row.meta)
                                                                    .size(10.5)
                                                                    .monospace()
                                                                    .color(if row.missing {
                                                                        accent_red()
                                                                    } else {
                                                                        accent_cyan()
                                                                    }),
                                                            );
                                                        },
                                                    );
                                                });
                                            })
                                            .response;
                                        let interact = ui.interact(
                                            resp.rect,
                                            ui.scope_id().with(("cleanup_row", self.tab as u8, idx)),
                                            egui::Sense::click(),
                                        );
                                        if interact.hovered() {
                                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                        }
                                        if interact.clicked() {
                                            clicked_row = Some(idx);
                                        }
                                    }
                                });
                        }
                    });

                if let Some(idx) = clicked_row {
                    self.active_sel_mut()
                        .apply_click(idx, &ids, ctrl_held, shift_held);
                    self.confirm_clear = false;
                }

                ui.add_space(6.0);

                // Hint + selection count
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(lang.entry("Click / Ctrl+Click / Shift+Click / Ctrl+A").label)
                            .size(10.5)
                            .color(text_muted()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(
                                lang.entry("{} selected")
                                    .label
                                    .replace("{}", &selected_count.to_string()),
                            )
                            .size(10.5)
                            .color(accent_cyan()),
                        );
                    });
                });

                ui.add_space(8.0);

                // Action buttons
                ui.horizontal_wrapped(|ui| {
                    let del_sel_btn = egui::Button::new(
                        RichText::new(format!(
                            "🗑 {} ({})",
                            lang.entry("Delete selected").label,
                            selected_count
                        ))
                        .size(11.5),
                    );
                    if ui
                        .add_enabled(selected_count > 0, del_sel_btn)
                        .clicked()
                    {
                        let chosen: Vec<String> = match self.tab {
                            CleanupTab::Timestamps => self.ts_sel.selected.iter().cloned().collect(),
                            CleanupTab::AutoChapters => {
                                self.auto_sel.selected.iter().cloned().collect()
                            }
                            CleanupTab::SkipZones => {
                                self.skip_sel.selected.iter().cloned().collect()
                            }
                        };
                        delete_ids = Some(chosen);
                        self.confirm_clear = false;
                    }

                    let sim_count = similar_ids.len();
                    let del_sim_btn = egui::Button::new(
                        RichText::new(format!(
                            "≈ {} ({})",
                            lang.entry("Delete similar").label,
                            sim_count
                        ))
                        .size(11.5),
                    );
                    if ui
                        .add_enabled(selected_count > 0 && sim_count > 0, del_sim_btn)
                        .clicked()
                    {
                        delete_ids = Some(similar_ids.clone());
                        self.confirm_clear = false;
                    }

                    let miss_count = missing_ids.len();
                    let del_miss_btn = egui::Button::new(
                        RichText::new(format!(
                            "⚠ {} ({})",
                            lang.entry("Delete missing").label,
                            miss_count
                        ))
                        .size(11.5)
                        .color(if miss_count > 0 {
                            accent_orange()
                        } else {
                            text_muted()
                        }),
                    );
                    if ui.add_enabled(miss_count > 0, del_miss_btn).clicked() {
                        delete_ids = Some(missing_ids.clone());
                        self.confirm_clear = false;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let clear_label = if self.confirm_clear {
                            format!("❗ {}", lang.entry("Confirm clear?").label)
                        } else {
                            format!("💥 {}", lang.entry("Clear all").label)
                        };
                        let clear_btn = egui::Button::new(
                            RichText::new(clear_label)
                                .size(11.5)
                                .color(if rows.is_empty() {
                                    text_muted()
                                } else {
                                    Color32::WHITE
                                })
                                .strong(),
                        )
                        .fill(if rows.is_empty() {
                            bg_card()
                        } else if self.confirm_clear {
                            accent_red()
                        } else {
                            accent_red().linear_multiply(0.55)
                        });
                        if ui.add_enabled(!rows.is_empty(), clear_btn).clicked() {
                            if self.confirm_clear {
                                do_clear_all = true;
                                self.confirm_clear = false;
                            } else {
                                self.confirm_clear = true;
                            }
                        }
                    });
                });
            });

        // Apply deletions
        if let Some(target_ids) = delete_ids
            && !target_ids.is_empty()
        {
            match self.tab {
                CleanupTab::Timestamps => {
                    config.delete_timestamps(&target_ids);
                    self.ts_sel.clear();
                }
                CleanupTab::AutoChapters => {
                    skip.delete_detected(&target_ids);
                    self.auto_sel.clear();
                }
                CleanupTab::SkipZones => {
                    let id_set: HashSet<&str> = target_ids.iter().map(String::as_str).collect();
                    let pairs: Vec<(ScopeTag, String)> = rows
                        .iter()
                        .filter(|r| id_set.contains(r.id.as_str()))
                        .filter_map(|r| r.scope.map(|s| (s, r.raw_key.clone())))
                        .collect();
                    skip.delete_rules(&pairs);
                    self.skip_sel.clear();
                }
            }
            modified = true;
        }

        if do_clear_all {
            match self.tab {
                CleanupTab::Timestamps => {
                    config.clear_all_timestamps();
                    self.ts_sel.clear();
                }
                CleanupTab::AutoChapters => {
                    skip.clear_all_detected();
                    self.auto_sel.clear();
                }
                CleanupTab::SkipZones => {
                    skip.clear_all_rules();
                    self.skip_sel.clear();
                }
            }
            modified = true;
        }

        if close_req || modal.should_close() {
            self.open = false;
            self.confirm_clear = false;
            CLEANUP_OPEN.store(false, Ordering::Relaxed);
            ctx.request_repaint();
        } else if modified {
            ctx.request_repaint();
        }

        modified
    }
}
