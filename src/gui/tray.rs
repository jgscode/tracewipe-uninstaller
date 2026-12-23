//! Ícone na bandeja e instância única. Os eventos chegam fora da thread da janela: viram um pedido
//! num canal, e `request_repaint` faz o `eframe` chamar `logic` mesmo com a janela escondida.
use eframe::egui;
use std::sync::mpsc::Sender;
use tracewipe::sys::wide;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject};

#[derive(Clone, Copy, Debug)]
pub enum Request {
    Show,
    Quit,
}

/// O mesmo nome está em `AppMutex` no instalador, que assim pede para fechar antes de atualizar.
const INSTANCE: &str = "TraceWipeInstance";
/// Sinalizado por uma segunda execução para a primeira se mostrar.
const SHOW: &str = "TraceWipeShow";

fn show_event() -> HANDLE {
    let name = wide(SHOW);
    unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) }
}

/// Verdadeiro se já há uma instância. O mutex fica aberto até o processo terminar.
pub fn already_running() -> bool {
    let name = wide(INSTANCE);
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS
    }
}

pub fn show_running() {
    unsafe { SetEvent(show_event()) };
}

/// Instala os recebedores de eventos (uma vez por processo).
pub fn listen(ctx: &egui::Context, requests: Sender<Request>) {
    let send = {
        let ctx = ctx.clone();
        move |request| {
            let _ = requests.send(request);
            ctx.request_repaint();
        }
    };
    let clicked = send.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            clicked(Request::Show);
        }
    }));
    let chosen = send.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        chosen(if event.id.0 == "sair" { Request::Quit } else { Request::Show });
    })));
    let event = show_event() as usize;
    std::thread::spawn(move || {
        while unsafe { WaitForSingleObject(event as HANDLE, INFINITE) } == 0 {
            send(Request::Show);
        }
    });
}

/// O ícone some quando o valor é descartado. Precisa ser criado na thread da janela.
pub fn create() -> Result<TrayIcon, String> {
    let e = |e: &dyn std::fmt::Display| format!("ícone da bandeja: {e}");
    let png = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/tracewipe.png")).map_err(|x| e(&x))?;
    let icon = Icon::from_rgba(png.rgba, png.width, png.height).map_err(|x| e(&x))?;
    let menu = Menu::new();
    for (id, text) in [("abrir", "Abrir o TraceWipe"), ("sair", "Sair")] {
        menu.append(&MenuItem::with_id(id, text, true, None)).map_err(|x| e(&x))?;
    }
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("TraceWipe")
        .with_icon(icon)
        .build()
        .map_err(|x| e(&x))
}
