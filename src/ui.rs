//! Embeddable visual `.AIP` editor UI (`egui`).
//!
//! [`AipEditorPanel`] has no `eframe` dependency so a future all-in-one ROSE
//! development tool can host it inside any tab, window, or central panel.

use std::path::{Path, PathBuf};

use egui::{Color32, RichText, ScrollArea, Stroke, Vec2};

use crate::aip::{
    AiAction, AiCondition, AiEvent, AipFile, AipTemplateKind, Category, CmpOp, IssueSeverity,
    MutOp, StatType, ValidationIssue, ACTION_PALETTE, CONDITION_PALETTE, STANDARD_PATTERN_HINTS,
};
use crate::data::{detect_default_root, GameData};

mod theme {
    use egui::Color32;

    pub const ACCENT: Color32 = Color32::from_rgb(236, 130, 152);
    pub const ACCENT_STRONG: Color32 = Color32::from_rgb(178, 62, 88);
    pub const ACCENT_DIM: Color32 = Color32::from_rgb(96, 46, 60);

    pub const BG_APP: Color32 = Color32::from_rgb(24, 26, 33);
    pub const BG_BAR: Color32 = Color32::from_rgb(18, 20, 26);
    pub const BG_CARD: Color32 = Color32::from_rgb(33, 36, 45);
    pub const BG_NESTED: Color32 = Color32::from_rgb(26, 28, 36);
    pub const BG_INPUT: Color32 = Color32::from_rgb(16, 18, 24);
    pub const OUTLINE: Color32 = Color32::from_rgb(56, 61, 75);

    pub const TEXT: Color32 = Color32::from_rgb(220, 224, 234);
    pub const MUTED: Color32 = Color32::from_rgb(145, 152, 168);
    pub const GOOD: Color32 = Color32::from_rgb(125, 200, 140);
    pub const WARN: Color32 = Color32::from_rgb(232, 181, 86);
    pub const ERR: Color32 = Color32::from_rgb(240, 115, 115);
    pub const INFO: Color32 = Color32::from_rgb(125, 175, 255);
}

pub fn apply_theme(ctx: &egui::Context) {
    use egui::{FontFamily, FontId, Rounding, TextStyle};
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(18.0_f32, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(13.5_f32, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.5_f32, FontFamily::Proportional),
    );
    style.spacing.item_spacing = Vec2::new(8.0_f32, 6.0_f32);
    style.spacing.button_padding = Vec2::new(10.0_f32, 5.0_f32);

    let v = &mut style.visuals;
    v.window_fill = theme::BG_APP;
    v.panel_fill = theme::BG_APP;
    v.faint_bg_color = theme::BG_NESTED;
    v.extreme_bg_color = theme::BG_INPUT;
    v.selection.bg_fill = theme::ACCENT_DIM;
    v.selection.stroke = Stroke::new(1.0_f32, theme::ACCENT);
    v.widgets.noninteractive.bg_fill = theme::BG_CARD;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme::OUTLINE);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, theme::TEXT);
    v.widgets.inactive.bg_fill = theme::BG_NESTED;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, theme::OUTLINE);
    v.widgets.hovered.bg_fill = Color32::from_rgb(46, 50, 62);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme::ACCENT_DIM);
    v.widgets.active.bg_fill = theme::ACCENT_STRONG;
    v.widgets.noninteractive.rounding = Rounding::same(6.0_f32);
    v.widgets.inactive.rounding = Rounding::same(6.0_f32);
    v.widgets.hovered.rounding = Rounding::same(6.0_f32);
    v.widgets.active.rounding = Rounding::same(6.0_f32);
    ctx.set_style(style);
}

/// Reusable state for the visual `.AIP` editor.
pub struct AipEditorPanel {
    pub data: Option<GameData>,
    pub data_error: Option<String>,
    pub file_search: String,

    pub current_path: Option<PathBuf>,
    pub aip: AipFile,
    pub saved_snapshot: Vec<u8>,
    pub selected_pattern: usize,
    pub status: String,
    pub error_banner: Option<String>,

    // Searchable picker state (keyed by widget id)
    picker_queries: std::collections::HashMap<String, String>,

    // Add condition / action modal
    add_modal: Option<AddModal>,
    // New from template modal
    new_modal: Option<NewTemplateModal>,
    // Show FILE_AI registration confirmation / info
    show_issues_panel: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AddKind {
    Condition,
    Action,
}

struct AddModal {
    kind: AddKind,
    pattern_idx: usize,
    event_idx: usize,
    search: String,
    category: Option<Category>,
}

struct NewTemplateModal {
    template: AipTemplateKind,
    npc_id: i32,
    npc_search: String,
    filename: String,
    register_in_file_ai: bool,
}

impl Default for AipEditorPanel {
    fn default() -> Self {
        Self::new(detect_default_root())
    }
}

impl AipEditorPanel {
    pub fn new(initial_root: Option<PathBuf>) -> Self {
        let aip = AipFile::default();
        let saved_snapshot = aip.to_bytes().unwrap_or_default();
        let mut panel = Self {
            data: None,
            data_error: None,
            file_search: String::new(),
            current_path: None,
            aip,
            saved_snapshot,
            selected_pattern: 1, // Idle is the most commonly edited pattern
            status: "Ready".into(),
            error_banner: None,
            picker_queries: std::collections::HashMap::new(),
            add_modal: None,
            new_modal: None,
            show_issues_panel: false,
        };
        if let Some(root) = initial_root {
            panel.load_data_root(root);
        }
        panel
    }

    pub fn is_dirty(&self) -> bool {
        self.aip.to_bytes().ok().as_deref() != Some(self.saved_snapshot.as_slice())
    }

    pub fn load_data_root(&mut self, root: PathBuf) {
        match GameData::load(&root) {
            Ok(gd) => {
                self.status = format!(
                    "Loaded {} ({} .AIP files, {} NPCs, {} skills)",
                    root.display(),
                    gd.catalog.len(),
                    gd.npcs.len(),
                    gd.skills.len()
                );
                self.data_error = None;
                self.data = Some(gd);
            }
            Err(e) => {
                self.data_error = Some(format!("Could not load data folder: {e:#}"));
                self.data = None;
            }
        }
    }

    pub fn open_aip_file(&mut self, path: PathBuf) {
        match std::fs::read(&path).and_then(|bytes| {
            AipFile::parse(&bytes)
                .map(|parsed| (parsed, bytes))
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        }) {
            Ok((parsed, bytes)) => {
                self.current_path = Some(path.clone());
                self.aip = parsed;
                self.saved_snapshot = bytes;
                if self.selected_pattern >= self.aip.patterns.len() {
                    self.selected_pattern = 0;
                }
                self.error_banner = None;
                self.status = format!("Opened {}", path.display());
            }
            Err(e) => {
                self.error_banner = Some(format!("Failed to open {}: {e:#}", path.display()));
            }
        }
    }

    pub fn save_current(&mut self) {
        let Some(path) = self.current_path.clone() else {
            self.save_as();
            return;
        };
        self.write_to_path(&path);
    }

    pub fn save_as(&mut self) {
        let mut dlg = rfd::FileDialog::new().add_filter("ROSE AI Script", &["aip", "AIP"]);
        if let Some(gd) = &self.data {
            dlg = dlg.set_directory(&gd.ai_dir);
        }
        if let Some(p) = &self.current_path {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                dlg = dlg.set_file_name(name);
            }
        }
        if let Some(path) = dlg.save_file() {
            self.write_to_path(&path);
        }
    }

    fn write_to_path(&mut self, path: &Path) {
        match self.aip.to_bytes().and_then(|bytes| {
            std::fs::write(path, &bytes)?;
            Ok(bytes)
        }) {
            Ok(bytes) => {
                self.current_path = Some(path.to_path_buf());
                self.saved_snapshot = bytes;
                self.error_banner = None;
                self.status = format!("Saved {}", path.display());
                if let Some(gd) = &mut self.data {
                    let _ = gd.refresh_catalog();
                }
            }
            Err(e) => {
                self.error_banner = Some(format!("Failed to save {}: {e:#}", path.display()));
            }
        }
    }

    /// Top-level `egui::Context` entry point for standalone or docked full-window usage.
    pub fn show_panels(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("aip_top_bar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_BAR)
                    .inner_margin(egui::Margin::symmetric(12.0_f32, 8.0_f32)),
            )
            .show(ctx, |ui| self.top_bar_ui(ui));

        egui::TopBottomPanel::bottom("aip_status_bar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_BAR)
                    .inner_margin(egui::Margin::symmetric(12.0_f32, 5.0_f32)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status).color(theme::MUTED));
                    if let Some(err) = &self.error_banner {
                        ui.separator();
                        ui.colored_label(theme::ERR, err);
                    }
                });
            });

        egui::SidePanel::left("aip_browser")
            .resizable(true)
            .default_width(290.0_f32)
            .min_width(220.0_f32)
            .show(ctx, |ui| self.sidebar_ui(ui));

        egui::CentralPanel::default().show(ctx, |ui| self.editor_ui(ui));

        self.show_modals(ctx);
    }

    /// Embedded entry point: renders the entire editor inside an arbitrary `egui::Ui`
    /// (for integration into a future all-in-one ROSE development suite).
    pub fn show_embedded(&mut self, ui: &mut egui::Ui) {
        self.top_bar_ui(ui);
        ui.separator();
        ui.columns(2, |cols| {
            cols[0].set_max_width(300.0_f32);
            self.sidebar_ui(&mut cols[0]);
            self.editor_ui(&mut cols[1]);
        });
        self.show_modals(ui.ctx());
    }

    fn top_bar_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("ROSE .AIP Visual Editor")
                    .strong()
                    .size(16.0_f32)
                    .color(theme::ACCENT),
            );
            ui.separator();

            if ui.button("Data Folder…").clicked() {
                if let Some(folder) = rfd::FileDialog::new()
                    .set_title("Select game data folder (containing 3DDATA/)")
                    .pick_folder()
                {
                    self.load_data_root(folder);
                }
            }
            if ui.button("Open .AIP…").clicked() {
                let mut dlg =
                    rfd::FileDialog::new().add_filter("ROSE AI Script", &["aip", "AIP"]);
                if let Some(gd) = &self.data {
                    dlg = dlg.set_directory(&gd.ai_dir);
                }
                if let Some(file) = dlg.pick_file() {
                    self.open_aip_file(file);
                }
            }
            if ui.button("+ New from Template…").clicked() {
                self.new_modal = Some(NewTemplateModal {
                    template: AipTemplateKind::TimedQuestInGameNight,
                    npc_id: 1104,
                    npc_search: String::new(),
                    filename: "NPC_new.aip".into(),
                    register_in_file_ai: self.data.is_some(),
                });
            }

            ui.separator();
            let dirty = self.is_dirty();
            let save_btn = egui::Button::new(if dirty { "Save *" } else { "Save" }).fill(
                if dirty {
                    theme::ACCENT_STRONG
                } else {
                    theme::BG_CARD
                },
            );
            if ui.add(save_btn).clicked() {
                self.save_current();
            }
            if ui.button("Save As…").clicked() {
                self.save_as();
            }
            if ui
                .add_enabled(
                    dirty && self.current_path.is_some(),
                    egui::Button::new("Revert"),
                )
                .clicked()
            {
                if let Some(p) = self.current_path.clone() {
                    self.open_aip_file(p);
                }
            }

            if let (Some(path), Some(gd)) = (&self.current_path, &self.data) {
                let is_inside_ai_dir = path.starts_with(&gd.ai_dir);
                let fname = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_string();
                let is_registered = gd
                    .catalog
                    .iter()
                    .find(|c| c.full_path == *path)
                    .is_some_and(|c| !c.file_ai_rows.is_empty());
                if is_inside_ai_dir && !is_registered && !fname.is_empty() {
                    ui.separator();
                    if ui.button("Register in FILE_AI.STB").clicked() {
                        match self
                            .data
                            .as_mut()
                            .unwrap()
                            .ensure_registered_in_file_ai(&fname)
                        {
                            Ok(row) => {
                                self.status =
                                    format!("Registered {fname} at FILE_AI.STB row {row}");
                            }
                            Err(e) => {
                                self.error_banner =
                                    Some(format!("Failed to register in FILE_AI.STB: {e:#}"));
                            }
                        }
                    }
                }
            }
        });
    }

    fn sidebar_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("AI Scripts");
        if let Some(err) = &self.data_error {
            ui.colored_label(theme::WARN, err);
        }
        let Some(gd) = &self.data else {
            ui.label(
                RichText::new(
                    "Pick a data folder (e.g. dev/data or data) to browse .AIP files and show NPC, Skill, Item, and Message names.",
                )
                .color(theme::MUTED),
            );
            return;
        };

        ui.horizontal(|ui| {
            ui.label("Filter:");
            ui.add(
                egui::TextEdit::singleline(&mut self.file_search)
                    .hint_text("filename, NPC name, or AI #")
                    .desired_width(f32::INFINITY),
            );
        });
        ui.add_space(4.0_f32);

        let q = self.file_search.trim().to_ascii_lowercase();
        let mut clicked_path: Option<PathBuf> = None;

        ScrollArea::vertical()
            .id_source("aip_catalog_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for entry in &gd.catalog {
                    let row_match = entry
                        .file_ai_rows
                        .iter()
                        .any(|r| r.to_string().contains(&q));
                    let npc_match = entry.used_by_npcs.iter().any(|n| {
                        n.name.to_ascii_lowercase().contains(&q) || n.id.to_string().contains(&q)
                    });
                    if !q.is_empty()
                        && !entry.label.to_ascii_lowercase().contains(&q)
                        && !row_match
                        && !npc_match
                    {
                        continue;
                    }

                    let selected = self
                        .current_path
                        .as_ref()
                        .is_some_and(|p| p == &entry.full_path);

                    let mut subtitle_parts = Vec::new();
                    if !entry.file_ai_rows.is_empty() {
                        let rows: Vec<String> =
                            entry.file_ai_rows.iter().map(|r| format!("#{r}")).collect();
                        subtitle_parts.push(format!("AI {}", rows.join(",")));
                    } else {
                        subtitle_parts.push("unregistered".into());
                    }
                    if !entry.used_by_npcs.is_empty() {
                        let first = &entry.used_by_npcs[0];
                        if entry.used_by_npcs.len() == 1 {
                            subtitle_parts.push(format!("{} (#{})", first.name, first.id));
                        } else {
                            subtitle_parts.push(format!(
                                "{} +{} more",
                                first.name,
                                entry.used_by_npcs.len() - 1
                            ));
                        }
                    }

                    let resp = ui.selectable_label(
                        selected,
                        RichText::new(&entry.label).strong(),
                    );
                    ui.label(
                        RichText::new(format!("  {}", subtitle_parts.join(" · ")))
                            .small()
                            .color(theme::MUTED),
                    );
                    if resp.clicked() {
                        clicked_path = Some(entry.full_path.clone());
                    }
                }
            });

        if let Some(p) = clicked_path {
            self.open_aip_file(p);
        }
    }

    fn editor_ui(&mut self, ui: &mut egui::Ui) {
        // Header card: file name, settings, validation summary
        let issues = self.aip.validate();
        let err_count = issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Error)
            .count();
        let warn_count = issues
            .iter()
            .filter(|i| i.severity == IssueSeverity::Warning)
            .count();

        egui::Frame::none()
            .fill(theme::BG_CARD)
            .stroke(Stroke::new(1.0_f32, theme::OUTLINE))
            .rounding(6.0_f32)
            .inner_margin(10.0_f32)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let fname = self
                        .current_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .unwrap_or("Unsaved AI");
                    ui.label(
                        RichText::new(fname)
                            .strong()
                            .size(16.0_f32)
                            .color(theme::TEXT),
                    );
                    if self.is_dirty() {
                        ui.label(RichText::new("(unsaved changes)").color(theme::WARN));
                    }
                    ui.separator();

                    let mut title = self.aip.title_display();
                    ui.label("Title:");
                    if ui
                        .add(egui::TextEdit::singleline(&mut title).desired_width(180.0_f32))
                        .changed()
                    {
                        self.aip.set_title(&title);
                    }

                    ui.separator();
                    ui.label("Idle check (sec):");
                    ui.add(
                        egui::DragValue::new(&mut self.aip.idle_interval_sec)
                            .clamp_range(1..=3600),
                    );

                    ui.label("Damaged chance (%):");
                    ui.add(
                        egui::DragValue::new(&mut self.aip.damaged_rate_pct)
                            .clamp_range(0..=100)
                            .suffix("%"),
                    );

                    ui.separator();
                    let badge_text = if err_count == 0 && warn_count == 0 {
                        RichText::new("No issues").color(theme::GOOD)
                    } else {
                        let col = if err_count > 0 {
                            theme::ERR
                        } else {
                            theme::WARN
                        };
                        RichText::new(format!("{err_count} errors, {warn_count} warnings"))
                            .color(col)
                    };
                    if ui.button(badge_text).clicked() && !issues.is_empty() {
                        self.show_issues_panel = !self.show_issues_panel;
                    }
                });
            });

        if self.show_issues_panel && !issues.is_empty() {
            ui.add_space(4.0_f32);
            egui::Frame::none()
                .fill(theme::BG_NESTED)
                .stroke(Stroke::new(1.0_f32, theme::WARN))
                .rounding(6.0_f32)
                .inner_margin(8.0_f32)
                .show(ui, |ui| {
                    for iss in &issues {
                        let pat_name = self
                            .aip
                            .patterns
                            .get(iss.pattern)
                            .map(|p| p.name_display(iss.pattern))
                            .unwrap_or_else(|| format!("Pattern {}", iss.pattern));
                        let col = match iss.severity {
                            IssueSeverity::Error => theme::ERR,
                            IssueSeverity::Warning => theme::WARN,
                        };
                        ui.colored_label(
                            col,
                            format!("[{pat_name} → Event #{}] {}", iss.event + 1, iss.message),
                        );
                    }
                });
        }

        ui.add_space(6.0_f32);

        // Pattern tabs
        ui.horizontal_wrapped(|ui| {
            for pi in 0..self.aip.patterns.len() {
                let pat = &self.aip.patterns[pi];
                let short = crate::aip::STANDARD_PATTERN_NAMES
                    .get(pi)
                    .copied()
                    .unwrap_or("Pattern");
                let label = format!("{short} ({})", pat.events.len());
                let active = self.selected_pattern == pi;
                let btn = egui::Button::new(
                    RichText::new(label).color(if active {
                        Color32::WHITE
                    } else {
                        theme::TEXT
                    }),
                )
                .fill(if active {
                    theme::ACCENT_STRONG
                } else {
                    theme::BG_CARD
                });
                if ui.add(btn).clicked() {
                    self.selected_pattern = pi;
                }
            }
        });

        let pi = self.selected_pattern;
        if pi >= self.aip.patterns.len() {
            return;
        }

        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            if let Some(hint) = STANDARD_PATTERN_HINTS.get(pi) {
                ui.label(RichText::new(*hint).color(theme::MUTED));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(RichText::new("+ Add Event").color(theme::ACCENT))
                    .clicked()
                {
                    let n = self.aip.patterns[pi].events.len() + 1;
                    self.aip.patterns[pi]
                        .events
                        .push(AiEvent::new(&format!("Event_{n}")));
                }
            });
        });

        ui.add_space(4.0_f32);

        // Events list
        let mut move_ev: Option<(usize, isize)> = None;
        let mut dup_ev: Option<usize> = None;
        let mut del_ev: Option<usize> = None;
        let mut open_add: Option<(AddKind, usize)> = None;

        let ev_count = self.aip.patterns[pi].events.len();
        ScrollArea::vertical()
            .id_source(("events_scroll", pi))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if ev_count == 0 {
                    egui::Frame::none()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0_f32, theme::OUTLINE))
                        .rounding(6.0_f32)
                        .inner_margin(16.0_f32)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("No events in this pattern yet. Click '+ Add Event' to add behavior.")
                                    .color(theme::MUTED),
                            );
                        });
                }

                for ei in 0..ev_count {
                    let ev_issues: Vec<&ValidationIssue> = issues
                        .iter()
                        .filter(|i| i.pattern == pi && i.event == ei)
                        .collect();

                    let summary = {
                        let ev = &self.aip.patterns[pi].events[ei];
                        event_summary(ev, self.data.as_ref())
                    };

                    egui::Frame::none()
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if ev_issues
                                .iter()
                                .any(|i| i.severity == IssueSeverity::Error)
                            {
                                theme::ERR
                            } else if !ev_issues.is_empty() {
                                theme::WARN
                            } else {
                                theme::OUTLINE
                            },
                        ))
                        .rounding(6.0_f32)
                        .inner_margin(10.0_f32)
                        .show(ui, |ui| {
                            // Event header row
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("Event #{}", ei + 1))
                                        .strong()
                                        .color(theme::ACCENT),
                                );
                                let ev = &mut self.aip.patterns[pi].events[ei];
                                let mut name = ev.name_display();
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut name)
                                            .hint_text("Event label")
                                            .desired_width(140.0_f32),
                                    )
                                    .changed()
                                {
                                    ev.set_name(&name);
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Delete").clicked() {
                                            del_ev = Some(ei);
                                        }
                                        if ui.button("Duplicate").clicked() {
                                            dup_ev = Some(ei);
                                        }
                                        if ui
                                            .add_enabled(ei + 1 < ev_count, egui::Button::new("Down"))
                                            .clicked()
                                        {
                                            move_ev = Some((ei, 1));
                                        }
                                        if ui
                                            .add_enabled(ei > 0, egui::Button::new("Up"))
                                            .clicked()
                                        {
                                            move_ev = Some((ei, -1));
                                        }
                                    },
                                );
                            });

                            ui.label(RichText::new(summary).color(theme::INFO));

                            for iss in &ev_issues {
                                let col = match iss.severity {
                                    IssueSeverity::Error => theme::ERR,
                                    IssueSeverity::Warning => theme::WARN,
                                };
                                ui.colored_label(col, format!("! {}", iss.message));
                            }

                            ui.add_space(4.0_f32);

                            // Conditions section
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("IF ALL conditions pass:").strong(),
                                );
                                if ui.small_button("+ Add Condition").clicked() {
                                    open_add = Some((AddKind::Condition, ei));
                                }
                            });

                            let cond_len = self.aip.patterns[pi].events[ei].conditions.len();
                            if cond_len == 0 {
                                ui.label(
                                    RichText::new("  (Always runs — no conditions)")
                                        .small()
                                        .color(theme::MUTED),
                                );
                            }
                            let mut cond_move: Option<(usize, isize)> = None;
                            let mut cond_del: Option<usize> = None;
                            for ci in 0..cond_len {
                                let mut cond =
                                    self.aip.patterns[pi].events[ei].conditions[ci].clone();
                                egui::Frame::none()
                                    .fill(theme::BG_NESTED)
                                    .stroke(Stroke::new(1.0_f32, theme::OUTLINE))
                                    .rounding(4.0_f32)
                                    .inner_margin(6.0_f32)
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(cond.title())
                                                    .strong()
                                                    .color(theme::TEXT),
                                            );
                                            edit_condition_ui(
                                                ui,
                                                &mut cond,
                                                self.data.as_ref(),
                                                &mut self.picker_queries,
                                                format!("c_{pi}_{ei}_{ci}"),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.small_button("X").clicked() {
                                                        cond_del = Some(ci);
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            ci + 1 < cond_len,
                                                            egui::Button::new("v").small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        cond_move = Some((ci, 1));
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            ci > 0,
                                                            egui::Button::new("^").small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        cond_move = Some((ci, -1));
                                                    }
                                                },
                                            );
                                        });
                                    });
                                self.aip.patterns[pi].events[ei].conditions[ci] = cond;
                            }
                            if let Some((ci, delta)) = cond_move {
                                let target = (ci as isize + delta) as usize;
                                self.aip.patterns[pi].events[ei].conditions.swap(ci, target);
                            }
                            if let Some(ci) = cond_del {
                                self.aip.patterns[pi].events[ei].conditions.remove(ci);
                            }

                            ui.add_space(4.0_f32);

                            // Actions section
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("THEN execute actions:").strong(),
                                );
                                if ui.small_button("+ Add Action").clicked() {
                                    open_add = Some((AddKind::Action, ei));
                                }
                            });

                            let act_len = self.aip.patterns[pi].events[ei].actions.len();
                            if act_len == 0 {
                                ui.label(
                                    RichText::new("  (No actions)")
                                        .small()
                                        .color(theme::MUTED),
                                );
                            }
                            let mut act_move: Option<(usize, isize)> = None;
                            let mut act_del: Option<usize> = None;
                            for ai in 0..act_len {
                                let mut act =
                                    self.aip.patterns[pi].events[ei].actions[ai].clone();
                                egui::Frame::none()
                                    .fill(theme::BG_NESTED)
                                    .stroke(Stroke::new(1.0_f32, theme::OUTLINE))
                                    .rounding(4.0_f32)
                                    .inner_margin(6.0_f32)
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(act.title())
                                                    .strong()
                                                    .color(theme::TEXT),
                                            );
                                            edit_action_ui(
                                                ui,
                                                &mut act,
                                                self.data.as_ref(),
                                                &mut self.picker_queries,
                                                format!("a_{pi}_{ei}_{ai}"),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.small_button("X").clicked() {
                                                        act_del = Some(ai);
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            ai + 1 < act_len,
                                                            egui::Button::new("v").small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        act_move = Some((ai, 1));
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            ai > 0,
                                                            egui::Button::new("^").small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        act_move = Some((ai, -1));
                                                    }
                                                },
                                            );
                                        });
                                    });
                                self.aip.patterns[pi].events[ei].actions[ai] = act;
                            }
                            if let Some((ai, delta)) = act_move {
                                let target = (ai as isize + delta) as usize;
                                self.aip.patterns[pi].events[ei].actions.swap(ai, target);
                            }
                            if let Some(ai) = act_del {
                                self.aip.patterns[pi].events[ei].actions.remove(ai);
                            }
                        });
                    ui.add_space(6.0_f32);
                }
            });

        if let Some((ei, delta)) = move_ev {
            let target = (ei as isize + delta) as usize;
            self.aip.patterns[pi].events.swap(ei, target);
        }
        if let Some(ei) = dup_ev {
            let copy = self.aip.patterns[pi].events[ei].clone();
            self.aip.patterns[pi].events.insert(ei + 1, copy);
        }
        if let Some(ei) = del_ev {
            self.aip.patterns[pi].events.remove(ei);
        }
        if let Some((kind, event_idx)) = open_add {
            self.add_modal = Some(AddModal {
                kind,
                pattern_idx: pi,
                event_idx,
                search: String::new(),
                category: None,
            });
        }
    }

    fn show_modals(&mut self, ctx: &egui::Context) {
        if let Some(mut modal) = self.add_modal.take() {
            let mut keep = true;
            let mut picked = false;
            let title = match modal.kind {
                AddKind::Condition => "Add Condition",
                AddKind::Action => "Add Action",
            };
            egui::Window::new(title)
                .collapsible(false)
                .resizable(true)
                .default_width(540.0_f32)
                .default_height(460.0_f32)
                .open(&mut keep)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Search:");
                        ui.add(
                            egui::TextEdit::singleline(&mut modal.search)
                                .hint_text("e.g. night, clock, npc, skill, summon")
                                .desired_width(f32::INFINITY),
                        );
                    });

                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .selectable_label(modal.category.is_none(), "All")
                            .clicked()
                        {
                            modal.category = None;
                        }
                        let cats = match modal.kind {
                            AddKind::Condition => &[
                                Category::TimeAndSchedule,
                                Category::NpcAndVariables,
                                Category::CombatAndStats,
                                Category::NearbyUnits,
                                Category::LegacyOrSystem,
                            ][..],
                            AddKind::Action => &[
                                Category::NpcAndVariables,
                                Category::MessagesAndTriggers,
                                Category::SkillsAndActions,
                                Category::Movement,
                                Category::SpawningAndDrops,
                            ][..],
                        };
                        for &cat in cats {
                            if ui
                                .selectable_label(modal.category == Some(cat), cat.label())
                                .clicked()
                            {
                                modal.category = Some(cat);
                            }
                        }
                    });
                    ui.separator();

                    let q = modal.search.trim().to_ascii_lowercase();
                    ScrollArea::vertical()
                        .max_height(340.0_f32)
                        .show(ui, |ui| match modal.kind {
                            AddKind::Condition => {
                                for tmpl in CONDITION_PALETTE {
                                    if let Some(cat) = modal.category {
                                        if tmpl.category != cat {
                                            continue;
                                        }
                                    }
                                    if !q.is_empty()
                                        && !tmpl.label.to_ascii_lowercase().contains(&q)
                                        && !tmpl.summary.to_ascii_lowercase().contains(&q)
                                    {
                                        continue;
                                    }
                                    if ui
                                        .button(RichText::new(tmpl.label).strong())
                                        .clicked()
                                    {
                                        if let Some(ev) = self
                                            .aip
                                            .patterns
                                            .get_mut(modal.pattern_idx)
                                            .and_then(|p| p.events.get_mut(modal.event_idx))
                                        {
                                            ev.conditions.push((tmpl.build)());
                                        }
                                        picked = true;
                                    }
                                    ui.label(
                                        RichText::new(format!("  {}", tmpl.summary))
                                            .small()
                                            .color(theme::MUTED),
                                    );
                                }
                            }
                            AddKind::Action => {
                                for tmpl in ACTION_PALETTE {
                                    if let Some(cat) = modal.category {
                                        if tmpl.category != cat {
                                            continue;
                                        }
                                    }
                                    if !q.is_empty()
                                        && !tmpl.label.to_ascii_lowercase().contains(&q)
                                        && !tmpl.summary.to_ascii_lowercase().contains(&q)
                                    {
                                        continue;
                                    }
                                    if ui
                                        .button(RichText::new(tmpl.label).strong())
                                        .clicked()
                                    {
                                        if let Some(ev) = self
                                            .aip
                                            .patterns
                                            .get_mut(modal.pattern_idx)
                                            .and_then(|p| p.events.get_mut(modal.event_idx))
                                        {
                                            ev.actions.push((tmpl.build)());
                                        }
                                        picked = true;
                                    }
                                    ui.label(
                                        RichText::new(format!("  {}", tmpl.summary))
                                            .small()
                                            .color(theme::MUTED),
                                    );
                                }
                            }
                        });
                });
            if keep && !picked {
                self.add_modal = Some(modal);
            }
        }

        if let Some(mut modal) = self.new_modal.take() {
            let mut keep = true;
            let mut create_now = false;
            let mut cancel_now = false;
            egui::Window::new("Create New .AIP from Template")
                .collapsible(false)
                .resizable(false)
                .default_width(460.0_f32)
                .open(&mut keep)
                .show(ctx, |ui| {
                    ui.label("Choose a starting template:");
                    for &kind in &AipTemplateKind::ALL {
                        ui.radio_value(&mut modal.template, kind, kind.label());
                        ui.label(
                            RichText::new(format!("    {}", kind.description()))
                                .small()
                                .color(theme::MUTED),
                        );
                    }
                    ui.separator();

                    if matches!(
                        modal.template,
                        AipTemplateKind::TimedQuestInGameNight | AipTemplateKind::TimedQuestRealClock
                    ) {
                        ui.horizontal(|ui| {
                            ui.label("Target NPC:");
                            npc_picker(
                                ui,
                                "new_tmpl_npc",
                                &mut modal.npc_id,
                                &mut modal.npc_search,
                                self.data.as_ref(),
                            );
                        });
                    }

                    if self.data.is_some() {
                        ui.horizontal(|ui| {
                            ui.label("File name (under 3DDATA/AI/):");
                            ui.text_edit_singleline(&mut modal.filename);
                        });
                        ui.checkbox(
                            &mut modal.register_in_file_ai,
                            "Register new file in FILE_AI.STB on create",
                        );
                    }

                    ui.add_space(8.0_f32);
                    ui.horizontal(|ui| {
                        if ui
                            .button(RichText::new("Create").color(theme::GOOD).strong())
                            .clicked()
                        {
                            create_now = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel_now = true;
                        }
                    });
                });

            if create_now {
                let built = modal.template.build(modal.npc_id);
                self.aip = built;
                self.selected_pattern = 1;
                let ai_dir_opt = self.data.as_ref().map(|gd| gd.ai_dir.clone());
                if let Some(ai_dir) = ai_dir_opt {
                    let fname = if modal.filename.to_ascii_lowercase().ends_with(".aip") {
                        modal.filename.clone()
                    } else {
                        format!("{}.aip", modal.filename)
                    };
                    let target = ai_dir.join(&fname);
                    self.write_to_path(&target);
                    if modal.register_in_file_ai {
                        if let Some(gd) = &mut self.data {
                            match gd.ensure_registered_in_file_ai(&fname) {
                                Ok(row) => {
                                    self.status = format!(
                                        "Created {} and registered at FILE_AI.STB row {row}",
                                        target.display()
                                    );
                                }
                                Err(e) => {
                                    self.error_banner =
                                        Some(format!("Created file, but FILE_AI.STB failed: {e:#}"));
                                }
                            }
                        }
                    }
                } else {
                    self.current_path = None;
                    self.saved_snapshot.clear();
                    self.status = format!("Created template '{}'", modal.template.label());
                }
                keep = false;
            }

            if keep && !cancel_now {
                self.new_modal = Some(modal);
            }
        }
    }
}

fn event_summary(ev: &AiEvent, data: Option<&GameData>) -> String {
    let npc_fn = |id: i32| data.and_then(|d| d.npc_name(id));
    let skill_fn = |id: i32| data.and_then(|d| d.skill_name(id));
    let str_fn = |id: i32| data.and_then(|d| d.ai_string_for_id(id));

    let conds: Vec<String> = ev.conditions.iter().map(|c| c.describe(&npc_fn)).collect();
    let acts: Vec<String> = ev
        .actions
        .iter()
        .map(|a| a.describe(&npc_fn, &skill_fn, &str_fn))
        .collect();

    let if_part = if conds.is_empty() {
        "Always".to_string()
    } else {
        format!("IF {}", conds.join(" AND "))
    };
    let then_part = if acts.is_empty() {
        "do nothing".to_string()
    } else {
        acts.join("; ")
    };
    format!("{if_part}  ->  {then_part}")
}

// ---------------------------------------------------------------------------
// Per-Condition & Per-Action Inline Field Editors
// ---------------------------------------------------------------------------

fn edit_condition_ui(
    ui: &mut egui::Ui,
    cond: &mut AiCondition,
    data: Option<&GameData>,
    queries: &mut std::collections::HashMap<String, String>,
    wid: String,
) {
    match cond {
        AiCondition::Unused00 { flag, .. } => {
            ui.label("Flag:");
            ui.add(egui::DragValue::new(flag));
        }
        AiCondition::DamageAtLeast {
            damage,
            recv_or_give,
            ..
        } => {
            ui.label("Damage >=");
            ui.add(egui::DragValue::new(damage).clamp_range(0..=1_000_000));
            combo_u8(ui, &wid, recv_or_give, &[(0, "Received"), (1, "Given")]);
        }
        AiCondition::NearbyCharsCount {
            distance_m,
            is_allied,
            level_diff_min,
            level_diff_max,
            min_count,
            ..
        } => {
            combo_u8(ui, &wid, is_allied, &[(0, "Enemies"), (1, "Allies")]);
            ui.label("within");
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
            ui.label("count >=");
            ui.add(egui::DragValue::new(min_count));
            ui.label("lv diff:");
            ui.add(egui::DragValue::new(level_diff_min));
            ui.label("..");
            ui.add(egui::DragValue::new(level_diff_max));
        }
        AiCondition::LegacyNearbyChars16 {
            distance_m,
            is_allied,
            level_diff,
            min_count,
        } => {
            combo_u8(ui, &wid, is_allied, &[(0, "Enemies"), (1, "Allies")]);
            ui.add(egui::DragValue::new(distance_m).suffix("m"));
            ui.label("lv diff:");
            ui.add(egui::DragValue::new(level_diff));
            ui.label("count >=");
            ui.add(egui::DragValue::new(min_count));
        }
        AiCondition::DistanceFromSpawnAtLeast { distance_m } => {
            ui.label(">=");
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
        }
        AiCondition::TargetDistance {
            distance_m,
            more_less,
            ..
        } => {
            combo_u8(ui, &wid, more_less, &[(0, ">="), (1, "<=")]);
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
        }
        AiCondition::TargetStat {
            ab_type,
            diff,
            more_less,
            ..
        } => {
            stat_combo(ui, format!("{wid}_st"), ab_type);
            combo_u8(ui, format!("{wid}_ml"), more_less, &[(0, ">="), (1, "<=")]);
            ui.add(egui::DragValue::new(diff));
        }
        AiCondition::SelfHpPercent {
            hp_pct, more_less, ..
        } => {
            combo_u8(ui, &wid, more_less, &[(0, ">="), (1, "<=")]);
            ui.add(egui::DragValue::new(hp_pct).clamp_range(0..=100).suffix("%"));
        }
        AiCondition::RandomPercent { percent, .. } => {
            ui.add(egui::DragValue::new(percent).clamp_range(0..=100).suffix("%"));
        }
        AiCondition::FindNearbyChar {
            distance_m,
            level_diff_min,
            level_diff_max,
            is_allied,
            ..
        } => {
            combo_u8(ui, &wid, is_allied, &[(0, "Enemy"), (1, "Ally")]);
            ui.label("within");
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
            ui.label("lv diff:");
            ui.add(egui::DragValue::new(level_diff_min));
            ui.label("..");
            ui.add(egui::DragValue::new(level_diff_max));
        }
        AiCondition::AttackerNotCurrentTarget
        | AiCondition::NoOwner
        | AiCondition::OwnerHasTarget => {}
        AiCondition::AttackerVsTargetStat {
            ab_type, more_less, ..
        } => {
            stat_combo(ui, format!("{wid}_st"), ab_type);
            combo_u8(
                ui,
                format!("{wid}_ml"),
                more_less,
                &[(0, "Attacker > Target"), (1, "Attacker < Target")],
            );
        }
        AiCondition::AttackerStatNoTarget {
            ab_type,
            value,
            more_less,
            ..
        } => {
            stat_combo(ui, format!("{wid}_st"), ab_type);
            combo_u8(ui, format!("{wid}_ml"), more_less, &[(0, ">="), (1, "<=")]);
            ui.add(egui::DragValue::new(value));
        }
        AiCondition::InGameDayNight { when, .. } => {
            combo_u8(ui, &wid, when, &[(0, "Day"), (1, "Night")]);
        }
        AiCondition::HasStatus {
            check_target,
            status_type,
            have,
            ..
        } => {
            combo_u8(
                ui,
                format!("{wid}_t"),
                check_target,
                &[(0, "Self"), (1, "Current Target")],
            );
            combo_u8(
                ui,
                format!("{wid}_h"),
                have,
                &[(1, "Has"), (0, "Lacks")],
            );
            combo_u8(
                ui,
                format!("{wid}_s"),
                status_type,
                &[(0, "Harmful"), (1, "Beneficial"), (2, "Any Effect")],
            );
        }
        AiCondition::NpcVar {
            var_no, value, op, ..
        } => {
            ui.label("var[");
            ui.add(egui::DragValue::new(var_no).clamp_range(0..=19));
            ui.label("]");
            cmp_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(value));
        }
        AiCondition::WorldVar {
            var_no, value, op, ..
        }
        | AiCondition::EconomyVar {
            var_no, value, op, ..
        } => {
            ui.label("var[");
            ui.add(egui::DragValue::new(var_no).clamp_range(0..=255));
            ui.label("]");
            cmp_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(value));
        }
        AiCondition::MobVar {
            var_no, value, op, ..
        } => {
            ui.label("var[");
            ui.add(egui::DragValue::new(var_no).clamp_range(0..=4));
            ui.label("]");
            cmp_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(value));
        }
        AiCondition::SelectNpc { npc_id } => {
            let q = queries.entry(wid.clone()).or_default();
            npc_picker(ui, &wid, npc_id, q, data);
        }
        AiCondition::OwnerDistance { distance_m, op, .. } => {
            cmp_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
        }
        AiCondition::ZoneTimeRange {
            start_time,
            end_time,
        }
        | AiCondition::WorldTimeRange {
            start_time,
            end_time,
        } => {
            ui.label("from");
            ui.add(egui::DragValue::new(start_time));
            ui.label("to");
            ui.add(egui::DragValue::new(end_time));
        }
        AiCondition::SelfStat {
            ab_type, value, op, ..
        } => {
            stat_combo(ui, format!("{wid}_st"), ab_type);
            cmp_combo(ui, format!("{wid}_op"), op);
            ui.add(egui::DragValue::new(value));
        }
        AiCondition::RealClockDate {
            date,
            hour1,
            min1,
            hour2,
            min2,
            ..
        } => {
            ui.label("day (0=daily):");
            ui.add(egui::DragValue::new(date).clamp_range(0..=31));
            time_hm_edit(ui, "from", hour1, min1);
            time_hm_edit(ui, "to", hour2, min2);
        }
        AiCondition::RealClockWeekday {
            weekday,
            hour1,
            min1,
            hour2,
            min2,
            ..
        } => {
            combo_u8(
                ui,
                &wid,
                weekday,
                &[
                    (0, "Sun"),
                    (1, "Mon"),
                    (2, "Tue"),
                    (3, "Wed"),
                    (4, "Thu"),
                    (5, "Fri"),
                    (6, "Sat"),
                ],
            );
            time_hm_edit(ui, "from", hour1, min1);
            time_hm_edit(ui, "to", hour2, min2);
        }
        AiCondition::ChannelRange { x, y } => {
            ui.label("nX:");
            ui.add(egui::DragValue::new(x));
            ui.label("nY:");
            ui.add(egui::DragValue::new(y));
        }
        AiCondition::NearbyCharsCompare {
            distance_m,
            is_allied,
            level_diff_min,
            level_diff_max,
            chr_num,
            op,
            ..
        } => {
            combo_u8(ui, format!("{wid}_al"), is_allied, &[(0, "Enemies"), (1, "Allies")]);
            ui.label("within");
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
            cmp_combo(ui, format!("{wid}_op"), op);
            ui.add(egui::DragValue::new(chr_num));
            ui.label("lv diff:");
            ui.add(egui::DragValue::new(level_diff_min));
            ui.label("..");
            ui.add(egui::DragValue::new(level_diff_max));
        }
        AiCondition::IsClanMaster { target_type, .. } => {
            combo_u8(
                ui,
                &wid,
                target_type,
                &[(0, "Attacker"), (1, "Current Target")],
            );
        }
        AiCondition::LifetimeAtLeast { seconds } => {
            ui.label(">=");
            ui.add(egui::DragValue::new(seconds).clamp_range(0..=86400).suffix("s"));
        }
        AiCondition::Raw { typ, payload } => {
            ui.label(format!("0x{typ:08X} ({} payload bytes)", payload.len()));
        }
    }
}

fn edit_action_ui(
    ui: &mut egui::Ui,
    act: &mut AiAction,
    data: Option<&GameData>,
    queries: &mut std::collections::HashMap<String, String>,
    wid: String,
) {
    match act {
        AiAction::Stop
        | AiAction::SpecialAttack
        | AiAction::AttackNearest
        | AiAction::AttackFound
        | AiAction::Retaliate
        | AiAction::AttackNearest19
        | AiAction::Unused21
        | AiAction::Unused22
        | AiAction::Suicide
        | AiAction::FollowOwner
        | AiAction::AttackOwnerTarget => {}
        AiAction::Emotion { action, .. } => {
            ui.label("emotion #");
            ui.add(egui::DragValue::new(action));
        }
        AiAction::SayLocal { str_id } => {
            let q = queries.entry(wid.clone()).or_default();
            ai_string_picker(ui, &wid, str_id, q, data);
        }
        AiAction::LegacySayInline { raw } => {
            ui.label(format!("\"{}\"", crate::aip::decode_cp949_z(raw)));
        }
        AiAction::WanderCurrent {
            distance_m, speed, ..
        }
        | AiAction::WanderSpawn {
            distance_m, speed, ..
        }
        | AiAction::FleeFromTarget {
            distance_m, speed, ..
        } => {
            ui.add(egui::DragValue::new(distance_m).clamp_range(1..=500).suffix("m"));
            combo_u8(ui, &wid, speed, &[(0, "Walk"), (1, "Run")]);
        }
        AiAction::MoveToFound { speed, .. } => {
            combo_u8(ui, &wid, speed, &[(0, "Walk"), (1, "Run")]);
        }
        AiAction::AttackByStat {
            distance_m,
            ab_type,
            more_less,
            ..
        } => {
            ui.add(egui::DragValue::new(distance_m).clamp_range(1..=500).suffix("m"));
            stat_combo(ui, format!("{wid}_st"), ab_type);
            combo_u8(
                ui,
                format!("{wid}_ml"),
                more_less,
                &[(0, "Highest"), (1, "Lowest")],
            );
        }
        AiAction::TransformInto { monster_id, .. }
        | AiAction::SummonSelf { monster_id, .. } => {
            let mut id = *monster_id as i32;
            let q = queries.entry(wid.clone()).or_default();
            npc_picker(ui, &wid, &mut id, q, data);
            *monster_id = id.clamp(0, u16::MAX as i32) as u16;
        }
        AiAction::CallAllies { distance_m, count } => {
            ui.label("count:");
            ui.add(egui::DragValue::new(count).clamp_range(1..=100));
            ui.label("within");
            ui.add(egui::DragValue::new(distance_m).clamp_range(1..=500).suffix("m"));
        }
        AiAction::CallSameAllies { distance_m } | AiAction::RunAwayToSpawn { distance_m } => {
            ui.add(egui::DragValue::new(distance_m).clamp_range(1..=500).suffix("m"));
        }
        AiAction::DropRandomItem {
            items, to_owner, ..
        } => {
            for (idx, slot) in items.iter_mut().enumerate() {
                let swid = format!("{wid}_s{idx}");
                let q = queries.entry(swid.clone()).or_default();
                let mut val = *slot as i32;
                item_picker(ui, &swid, &mut val, q, data);
                *slot = val.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            }
            let mut owner_flag = to_owner.unwrap_or(0) != 0;
            if ui.checkbox(&mut owner_flag, "Owner priority").changed() {
                *to_owner = Some(if owner_flag { 1 } else { 0 });
            }
        }
        AiAction::LegacyDropItem32 { items, to_owner } => {
            for (idx, slot) in items.iter_mut().enumerate() {
                let swid = format!("{wid}_s{idx}");
                let q = queries.entry(swid.clone()).or_default();
                item_picker(ui, &swid, slot, q, data);
            }
            let mut owner_flag = *to_owner != 0;
            if ui.checkbox(&mut owner_flag, "Owner priority").changed() {
                *to_owner = if owner_flag { 1 } else { 0 };
            }
        }
        AiAction::CallSpecificMonster {
            monster_id,
            count,
            distance_m,
        } => {
            let mut id = *monster_id as i32;
            let q = queries.entry(wid.clone()).or_default();
            npc_picker(ui, &wid, &mut id, q, data);
            *monster_id = id.clamp(0, u16::MAX as i32) as u16;
            ui.label("x");
            ui.add(egui::DragValue::new(count).clamp_range(1..=100));
            ui.add(egui::DragValue::new(distance_m).clamp_range(1..=500).suffix("m"));
        }
        AiAction::SummonNear {
            monster_id,
            pos,
            distance_m,
            ..
        } => {
            let mut id = *monster_id as i32;
            let q = queries.entry(wid.clone()).or_default();
            npc_picker(ui, &wid, &mut id, q, data);
            *monster_id = id.clamp(0, u16::MAX as i32) as u16;
            combo_u8(
                ui,
                format!("{wid}_p"),
                pos,
                &[(0, "Near Self"), (1, "Near Attacker"), (2, "Near Target")],
            );
            ui.add(egui::DragValue::new(distance_m).clamp_range(0..=500).suffix("m"));
        }
        AiAction::CastSkill {
            target,
            skill_id,
            motion_id,
            ..
        } => {
            let q = queries.entry(wid.clone()).or_default();
            skill_picker(ui, &wid, skill_id, q, data);
            combo_u8(
                ui,
                format!("{wid}_t"),
                target,
                &[
                    (0, "On Found Char"),
                    (1, "On Current Target"),
                    (2, "On Self"),
                ],
            );
            ui.label("motion:");
            ui.add(egui::DragValue::new(motion_id).clamp_range(-1..=23));
        }
        AiAction::SetNpcVar {
            var_no, value, op, ..
        } => {
            ui.label("var[");
            ui.add(egui::DragValue::new(var_no).clamp_range(0..=19));
            ui.label("]");
            mut_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(value));
        }
        AiAction::SetWorldVar {
            var_no, value, op, ..
        }
        | AiAction::SetEconomyVar {
            var_no, value, op, ..
        } => {
            ui.label("var[");
            ui.add(egui::DragValue::new(var_no).clamp_range(0..=255));
            ui.label("]");
            mut_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(value));
        }
        AiAction::SetMobVar {
            var_no, value, op, ..
        } => {
            ui.label("var[");
            ui.add(egui::DragValue::new(var_no).clamp_range(0..=4));
            ui.label("]");
            mut_combo(ui, &wid, op);
            ui.add(egui::DragValue::new(value));
        }
        AiAction::Announce {
            msg_type, str_id, ..
        } => {
            combo_u8(
                ui,
                format!("{wid}_mt"),
                msg_type,
                &[(0, "Local Chat"), (1, "Zone Shout"), (2, "World Announce")],
            );
            let q = queries.entry(wid.clone()).or_default();
            ai_string_picker(ui, &wid, str_id, q, data);
        }
        AiAction::RunTrigger { trigger, .. } => {
            ui.label("trigger:");
            ui.add(egui::TextEdit::singleline(trigger).desired_width(150.0_f32));
        }
        AiAction::SetZonePk {
            zone_no, on_off, ..
        } => {
            ui.label("zone (0=cur):");
            ui.add(egui::DragValue::new(zone_no));
            combo_u8(ui, &wid, on_off, &[(0, "Off"), (1, "On")]);
        }
        AiAction::SetZoneRegen { zone_no, op, .. } => {
            ui.label("zone (0=cur):");
            ui.add(egui::DragValue::new(zone_no));
            combo_u8(ui, &wid, op, &[(0, "Off"), (1, "On"), (2, "Toggle")]);
        }
        AiAction::GiveOwnerItem { item_no, count } => {
            let q = queries.entry(wid.clone()).or_default();
            let mut val = *item_no as i32;
            item_picker(ui, &wid, &mut val, q, data);
            *item_no = val.clamp(0, i16::MAX as i32) as i16;
            ui.label("x");
            ui.add(egui::DragValue::new(count).clamp_range(1..=999));
        }
        AiAction::SummonSelfOwned {
            monster_id, master, ..
        } => {
            let mut id = *monster_id as i32;
            let q = queries.entry(wid.clone()).or_default();
            npc_picker(ui, &wid, &mut id, q, data);
            *monster_id = id.clamp(0, u16::MAX as i32) as u16;
            let mut own = *master != 0;
            if ui.checkbox(&mut own, "Owned by self").changed() {
                *master = if own { 1 } else { 0 };
            }
        }
        AiAction::SummonNearOwned {
            monster_id,
            pos,
            distance,
            master,
            ..
        } => {
            let mut id = *monster_id as i32;
            let q = queries.entry(wid.clone()).or_default();
            npc_picker(ui, &wid, &mut id, q, data);
            *monster_id = id.clamp(0, u16::MAX as i32) as u16;
            combo_u8(
                ui,
                format!("{wid}_p"),
                pos,
                &[(0, "Near Self"), (1, "Near Attacker"), (2, "Near Target")],
            );
            ui.label("dist:");
            ui.add(egui::DragValue::new(distance));
            let mut own = *master != 0;
            if ui.checkbox(&mut own, "Owned by self").changed() {
                *master = if own { 1 } else { 0 };
            }
        }
        AiAction::Raw { typ, payload } => {
            ui.label(format!("0x{typ:08X} ({} payload bytes)", payload.len()));
        }
    }
}

// ---------------------------------------------------------------------------
// Reusable Picker Widgets
// ---------------------------------------------------------------------------

fn combo_u8(ui: &mut egui::Ui, id: impl std::hash::Hash, val: &mut u8, options: &[(u8, &str)]) {
    let cur = options
        .iter()
        .find(|(k, _)| *k == *val)
        .map(|(_, l)| *l)
        .unwrap_or("Custom");
    egui::ComboBox::from_id_source(id)
        .selected_text(cur)
        .show_ui(ui, |ui| {
            for &(k, label) in options {
                ui.selectable_value(val, k, label);
            }
        });
}

fn stat_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, val: &mut u8) {
    let cur = StatType::from_u8(*val)
        .map(|s| s.label())
        .unwrap_or("Stat?");
    egui::ComboBox::from_id_source(id)
        .selected_text(cur)
        .show_ui(ui, |ui| {
            for s in StatType::ALL {
                ui.selectable_value(val, s as u8, s.label());
            }
        });
}

fn cmp_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, val: &mut u8) {
    let cur = CmpOp::from_u8(*val).map(|o| o.symbol()).unwrap_or("?op");
    egui::ComboBox::from_id_source(id)
        .selected_text(cur)
        .width(64.0_f32)
        .show_ui(ui, |ui| {
            for o in CmpOp::ALL {
                ui.selectable_value(val, o as u8, o.label());
            }
        });
}

fn mut_combo(ui: &mut egui::Ui, id: impl std::hash::Hash, val: &mut u8) {
    let cur = MutOp::from_u8(*val).map(|o| o.symbol()).unwrap_or("?op");
    egui::ComboBox::from_id_source(id)
        .selected_text(cur)
        .width(64.0_f32)
        .show_ui(ui, |ui| {
            for o in MutOp::ALL {
                ui.selectable_value(val, o as u8, o.label());
            }
        });
}

fn time_hm_edit(ui: &mut egui::Ui, label: &str, hour: &mut u8, min: &mut u8) {
    ui.label(label);
    ui.add(egui::DragValue::new(hour).clamp_range(0..=23).suffix("h"));
    ui.label(":");
    ui.add(egui::DragValue::new(min).clamp_range(0..=59).suffix("m"));
}

fn npc_picker(
    ui: &mut egui::Ui,
    id: &str,
    npc_id: &mut i32,
    query: &mut String,
    data: Option<&GameData>,
) {
    ui.add(egui::DragValue::new(npc_id).clamp_range(0..=65535));
    let Some(gd) = data else {
        return;
    };
    let label = gd
        .npc_name(*npc_id)
        .unwrap_or_else(|| format!("Unknown #{npc_id}"));
    egui::ComboBox::from_id_source((id, "npc"))
        .selected_text(label)
        .width(200.0_f32)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("Search NPC/monster…")
                    .desired_width(180.0_f32),
            );
            let q = query.trim().to_ascii_lowercase();
            let mut shown = 0;
            for n in &gd.npcs {
                if !q.is_empty()
                    && !n.name.to_ascii_lowercase().contains(&q)
                    && !n.id.to_string().contains(&q)
                {
                    continue;
                }
                let kind = if n.is_town_npc { "NPC" } else { "Mob" };
                ui.selectable_value(npc_id, n.id, format!("#{} [{}] {}", n.id, kind, n.name));
                shown += 1;
                if shown >= 60 {
                    ui.label(RichText::new("Type to narrow results…").small());
                    break;
                }
            }
        });
}

fn skill_picker(
    ui: &mut egui::Ui,
    id: &str,
    skill_id: &mut i16,
    query: &mut String,
    data: Option<&GameData>,
) {
    ui.add(egui::DragValue::new(skill_id).clamp_range(0..=32767));
    let Some(gd) = data else {
        return;
    };
    let label = gd
        .skill_name(*skill_id as i32)
        .unwrap_or_else(|| format!("Skill #{skill_id}"));
    egui::ComboBox::from_id_source((id, "skill"))
        .selected_text(label)
        .width(190.0_f32)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("Search skill…")
                    .desired_width(170.0_f32),
            );
            let q = query.trim().to_ascii_lowercase();
            let mut shown = 0;
            for sk in &gd.skills {
                if !q.is_empty()
                    && !sk.name.to_ascii_lowercase().contains(&q)
                    && !sk.id.to_string().contains(&q)
                {
                    continue;
                }
                ui.selectable_value(skill_id, sk.id as i16, format!("#{} {}", sk.id, sk.name));
                shown += 1;
                if shown >= 60 {
                    ui.label(RichText::new("Type to narrow results…").small());
                    break;
                }
            }
        });
}

fn ai_string_picker(
    ui: &mut egui::Ui,
    id: &str,
    str_id: &mut i32,
    query: &mut String,
    data: Option<&GameData>,
) {
    ui.label("ID:");
    ui.add(egui::DragValue::new(str_id).clamp_range(0..=10000));
    let Some(gd) = data else {
        return;
    };
    let preview = gd
        .ai_string_for_id(*str_id)
        .unwrap_or_else(|| "(empty)".into());
    let short: String = preview.chars().take(36).collect();
    egui::ComboBox::from_id_source((id, "str"))
        .selected_text(short)
        .width(240.0_f32)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("Search AI_s.STB message…")
                    .desired_width(220.0_f32),
            );
            let q = query.trim().to_ascii_lowercase();
            let mut shown = 0;
            for (idx, txt) in gd.ai_strings.iter().enumerate() {
                if txt.trim().is_empty() {
                    continue;
                }
                let id_val = (idx + 1) as i32; // CAI_EVENT::Load indexes str_id - 1
                if !q.is_empty()
                    && !txt.to_ascii_lowercase().contains(&q)
                    && !id_val.to_string().contains(&q)
                {
                    continue;
                }
                let snip: String = txt.chars().take(60).collect();
                ui.selectable_value(str_id, id_val, format!("#{id_val}: {snip}"));
                shown += 1;
                if shown >= 60 {
                    ui.label(RichText::new("Type to narrow results…").small());
                    break;
                }
            }
        });
}

fn item_picker(
    ui: &mut egui::Ui,
    id: &str,
    packed_id: &mut i32,
    query: &mut String,
    data: Option<&GameData>,
) {
    let Some(gd) = data else {
        ui.add(egui::DragValue::new(packed_id));
        return;
    };
    let label = if *packed_id <= 0 {
        "(empty)".into()
    } else {
        gd.item_label(*packed_id)
            .unwrap_or_else(|| format!("Packed #{packed_id}"))
    };
    egui::ComboBox::from_id_source((id, "item"))
        .selected_text(label)
        .width(160.0_f32)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("Search item…")
                    .desired_width(150.0_f32),
            );
            ui.selectable_value(packed_id, -1, "(empty / -1)");
            let q = query.trim().to_ascii_lowercase();
            let mut shown = 0;
            for it in &gd.items {
                if !q.is_empty()
                    && !it.name.to_ascii_lowercase().contains(&q)
                    && !it.packed_id.to_string().contains(&q)
                {
                    continue;
                }
                ui.selectable_value(
                    packed_id,
                    it.packed_id,
                    format!("[{}] {} (#{})", it.category_name, it.name, it.packed_id),
                );
                shown += 1;
                if shown >= 50 {
                    ui.label(RichText::new("Type to narrow results…").small());
                    break;
                }
            }
        });
}
