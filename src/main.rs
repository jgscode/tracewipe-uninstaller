#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod gui;

fn main() -> eframe::Result {
    let resume = std::env::args().any(|a| a == "--retomar");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 680.0])
            .with_min_inner_size([760.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native("LimpaTotal", options, Box::new(move |cc| Ok(Box::new(gui::Gui::new(&cc.egui_ctx, resume)))))
}
