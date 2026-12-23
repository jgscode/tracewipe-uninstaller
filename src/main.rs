#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod gui;

fn main() -> eframe::Result {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let resume = args.iter().any(|a| a == "--retomar");
    // Vindo do menu de contexto: --monitorar "instalador".
    let installer = args.iter().position(|a| a == "--monitorar").and_then(|i| args.get(i + 1)).map(Into::into);
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/limpatotal.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 720.0])
            .with_min_inner_size([760.0, 500.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native("LimpaTotal", options, Box::new(move |cc| Ok(Box::new(gui::Gui::new(&cc.egui_ctx, resume, installer)))))
}
