#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use aip_editor::ui::{apply_theme, AipEditorPanel};
use eframe::egui;

struct AipEditorApp {
    panel: AipEditorPanel,
}

impl AipEditorApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        Self {
            panel: AipEditorPanel::default(),
        }
    }
}

impl eframe::App for AipEditorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
            self.panel.save_current();
        }
        self.panel.show_panels(ctx);
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1340.0_f32, 820.0_f32])
            .with_min_inner_size([960.0_f32, 620.0_f32])
            .with_title("ROSE .AIP Visual Editor"),
        ..Default::default()
    };

    eframe::run_native(
        "ROSE .AIP Visual Editor",
        options,
        Box::new(|cc| Box::new(AipEditorApp::new(cc))),
    )
}
