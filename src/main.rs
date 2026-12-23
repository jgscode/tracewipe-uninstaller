#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod gui;

fn main() -> eframe::Result {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let resume = args.iter().any(|a| a == "--retomar");
    // Vindo do menu de contexto: --monitorar "instalador".
    let installer = args.iter().position(|a| a == "--monitorar").and_then(|i| args.get(i + 1)).map(Into::into);
    // Uma segunda abertura só traz a primeira para a frente; monitorar e retomar seguem seu caminho.
    if gui::tray::already_running() && !resume && installer.is_none() {
        gui::tray::show_running();
        return Ok(());
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/tracewipe.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 720.0])
            .with_min_inner_size([760.0, 500.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native("TraceWipe", options, Box::new(move |cc| Ok(Box::new(gui::Gui::new(&cc.egui_ctx, resume, installer)))))
}
