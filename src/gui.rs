//! Janela do TraceWipe. Tudo que demora roda em outra thread e devolve uma atualização de estado.
mod columns;
mod filters;
mod preferences;
mod theme;
pub mod tray;
mod views;

use eframe::egui;
use tracewipe::blockers::{self, Action, Blocker};
use tracewipe::features::{self, Feature};
use tracewipe::inventory::{self, App, Field, Source};
use tracewipe::remove::{self, Backup, Target};
use tracewipe::scan::{self, Residue, Risk};
use tracewipe::settings::{Settings, Theme};
use tracewipe::{media, monitor, protect, sys, uninstall, usage};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::SystemTime;

/// Largura da barra lateral de categorias.
const SIDEBAR: f32 = 68.0;

type Update = Box<dyn FnOnce(&mut Gui, &egui::Context) + Send>;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Apps,
    Store,
    Features,
    Leftovers,
    Backups,
    Monitor,
    Settings,
}

impl Tab {
    /// Sub-abas de "App".
    fn is_category(self) -> bool {
        matches!(self, Tab::Apps | Tab::Store | Tab::Features)
    }
}

/// Ícone ou tamanho calculado em segundo plano.
enum Media {
    Icon(String, media::Icon),
    Size(String, u64),
    Usage(Usage),
}

/// Último uso de cada programa com registro, e desde quando há registros.
#[derive(Default)]
struct Usage {
    last: HashMap<String, SystemTime>,
    since: Option<SystemTime>,
}

/// `Ok(Some)` = concluído sozinho; `Ok(None)` = nada a informar.
type MonitorResult = Result<Option<(String, usize)>, String>;

struct Leftovers {
    app: App,
    items: Vec<(Residue, bool)>,
    /// Varredura antes de desinstalar: somente leitura.
    preview: bool,
    /// KB de cada arquivo ou pasta, medidos em segundo plano.
    sizes: HashMap<PathBuf, u64>,
    measuring: Option<Receiver<(PathBuf, u64)>>,
}

/// KB ocupados pelos itens marcados, sem contar duas vezes o que está dentro de outro marcado,
/// e se ainda falta medir algum.
fn marked_kb(items: &[(Residue, bool)], sizes: &HashMap<PathBuf, u64>) -> (u64, bool) {
    let marked: Vec<&PathBuf> = items
        .iter()
        .filter(|i| i.1)
        .filter_map(|i| match &i.0.target {
            Target::Path(path) => Some(path),
            _ => None,
        })
        .collect();
    // Do mesmo caminho repetido (com outra caixa, por exemplo) conta o primeiro.
    let outer = |(i, path): &(usize, &&PathBuf)| {
        !marked.iter().enumerate().any(|(j, o)| {
            j != *i && protect::is_within(path, o) && (j < *i || protect::norm(path) != protect::norm(o))
        })
    };
    marked.iter().enumerate().filter(outer).fold((0, false), |(total, missing), (_, path)| match sizes.get(*path) {
        Some(kb) => (total + kb, missing),
        None => (total, true),
    })
}

/// A pasta é, ou contém, um item de "Preservar": removê-la levaria o item junto.
fn holds_kept(target: &Target, items: &[(Residue, bool)]) -> bool {
    let Target::Path(dir) = target else { return false };
    items.iter().any(|i| {
        matches!(&i.0.target, Target::Path(kept) if i.0.risk() == Risk::High && protect::is_within(kept, dir))
    })
}

/// "Marcar todos" não toca em "Preservar" nem no que o contém: isso só é marcado um a um.
fn mark_all(items: &mut [(Residue, bool)]) {
    let marks: Vec<bool> =
        items.iter().map(|i| i.0.risk() != Risk::High && !holds_kept(&i.0.target, items)).collect();
    items.iter_mut().zip(marks).for_each(|(item, mark)| item.1 |= mark);
}

fn mark_recommended(items: &mut [(Residue, bool)]) {
    let marks: Vec<bool> = items.iter().map(|i| i.0.preselected() && !holds_kept(&i.0.target, items)).collect();
    items.iter_mut().zip(marks).for_each(|(item, mark)| item.1 = mark);
}

/// Itens de "Preservar" que a remoção levaria: os marcados e os que estão dentro de pasta marcada.
fn endangered(items: &[(Residue, bool)]) -> Vec<String> {
    let inside_marked = |kept: &Target| {
        let Target::Path(kept) = kept else { return false };
        items.iter().any(|i| i.1 && matches!(&i.0.target, Target::Path(dir) if protect::is_within(kept, dir)))
    };
    items
        .iter()
        .filter(|i| i.0.risk() == Risk::High && (i.1 || inside_marked(&i.0.target)))
        .map(|i| i.0.target.to_string())
        .collect()
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Light => egui::ThemePreference::Light,
        Theme::Dark => egui::ThemePreference::Dark,
    });
}

/// Ícones primeiro, que são rápidos; depois o tamanho de quem não o declara.
fn load_media(apps: Vec<App>, send: impl Fn(Media) -> bool) {
    for app in &apps {
        let found = media::icon_location(&app.icon)
            .and_then(|(path, index)| media::load_icon(&path, index))
            .or_else(|| {
                let dir = app.location.as_deref()?;
                let exe = scan::children(dir).into_iter().find(|p| {
                    let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                    name.ends_with(".exe") && !name.contains("unins")
                })?;
                media::load_icon(&exe, 0)
            });
        if let Some(icon) = found
            && !send(Media::Icon(app.id.clone(), icon))
        {
            return;
        }
    }
    let records = usage::Records::collect();
    if !send(Media::Usage(Usage { last: records.last_uses(&apps), since: records.since() })) {
        return;
    }
    for app in apps.into_iter().filter(|a| a.size_kb.is_none()) {
        let Some(dir) = &app.location else { continue };
        // Nunca soma uma pasta genérica, como a raiz de Arquivos de Programas.
        let measurable = app.source == Source::Store || protect::check_path(dir, &[]).is_ok();
        if measurable && dir.is_dir() && !send(Media::Size(app.id, media::dir_size_kb(dir))) {
            return;
        }
    }
}

fn size_text(kb: u64) -> String {
    match kb {
        k if k >= 1 << 20 => format!("{:.1} GB", k as f64 / f64::from(1 << 20)),
        k if k >= 1 << 10 => format!("{:.1} MB", k as f64 / 1024.0),
        k => format!("{k} KB"),
    }
}

/// O endereço vem do registro: só http(s), aberto pelo Explorer para não herdar a elevação.
fn web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && !url.contains(['"', ' '])
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SortBy {
    Name,
    Publisher,
    Size,
    Date,
}

/// Ordena a lista; quem não tem o dado fica sempre no fim, nas duas direções.
fn sort_apps(apps: &mut Vec<&App>, by: SortBy, descending: bool, size: impl Fn(&App) -> Option<u64>) {
    let text = |value: &str| (!value.is_empty()).then(|| (0, value.to_lowercase()));
    let mut keyed: Vec<(Option<(u64, String)>, &App)> = apps
        .iter()
        .map(|&app| {
            let key = match by {
                SortBy::Name => text(&app.name),
                SortBy::Publisher => text(&app.publisher),
                SortBy::Size => size(app).map(|kb| (kb, String::new())),
                SortBy::Date => text(&app.install_date),
            };
            (key, app)
        })
        .collect();
    keyed.sort_by(|a, b| match (&a.0, &b.0) {
        (Some(x), Some(y)) if descending => y.cmp(x),
        (Some(x), Some(y)) => x.cmp(y),
        (x, y) => y.is_some().cmp(&x.is_some()),
    });
    *apps = keyed.into_iter().map(|(_, app)| app).collect();
}

#[derive(Clone)]
enum Pending {
    Uninstall(App),
    Forced(App),
    Remove,
    Kill(Action),
    Reboot(String),
    Purge(PathBuf, String),
    Feature { name: String, enable: bool },
    /// Fechar um programa ou desativar um item de inicialização.
    Resolve(Action),
    DiscardMonitor,
}

/// Item escolhido no menu de botão direito da lista.
#[derive(Clone, Copy)]
enum RowAction {
    Details,
    Uninstall,
    Preview,
    Blockers,
    Forced,
    OpenFolder,
    OpenSite,
    CopyName,
}

impl Pending {
    fn title(&self) -> &'static str {
        match self {
            Pending::Uninstall(_) => "Desinstalar programa",
            Pending::Forced(_) => "Remoção forçada",
            Pending::Remove => "Remover resíduos",
            Pending::Kill(_) => "Encerrar à força",
            Pending::Reboot(_) => "Reiniciar o computador",
            Pending::Purge(..) => "Excluir backup",
            Pending::Feature { .. } => "Recurso do Windows",
            Pending::Resolve(_) => "Liberar a desinstalação",
            Pending::DiscardMonitor => "Descartar monitoramento",
        }
    }
}

/// Enter confirma e Esc recusa. Tecla repetida não conta, e Enter sobre o botão "Não" recusa.
fn answer(events: &[egui::Event], no_focused: bool) -> Option<bool> {
    events.iter().find_map(|event| match event {
        egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => Some(false),
        egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. } => Some(!no_focused),
        _ => None,
    })
}

pub struct Gui {
    root: Result<PathBuf, String>,
    tab: Tab,
    /// Última sub-aba de "App" aberta.
    category: Tab,
    apps: Vec<App>,
    /// `None` até a aba ser aberta pela primeira vez.
    features: Option<Vec<Feature>>,
    filter: String,
    field: Field,
    about: bool,
    filters: filters::Filters,
    /// Unidades com programas instalados, com o nome de cada uma.
    drives: Vec<(char, String)>,
    /// `None` enquanto os registros de uso são lidos.
    usage: Option<Usage>,
    icons: HashMap<String, egui::TextureHandle>,
    sizes: HashMap<String, u64>,
    media: Option<Receiver<Media>>,
    selected: Option<String>,
    blockers: Vec<Blocker>,
    leftovers: Option<Leftovers>,
    backup: Backup,
    /// (local, id, rótulo, itens) de todas as quarentenas.
    backups: Vec<(PathBuf, String, String, usize)>,
    settings: Settings,
    autostart: bool,
    tray: Option<tray_icon::TrayIcon>,
    requests: Receiver<tray::Request>,
    start_hidden: bool,
    quitting: bool,
    monitor_name: String,
    /// Instalador em execução (ou seletor de arquivo aberto).
    monitor_job: Option<Receiver<MonitorResult>>,
    confirm: Option<(String, Pending)>,
    no_focused: bool,
    log: Vec<String>,
    busy: Option<(String, Receiver<Update>)>,
    /// Aviso no centro enquanto `busy`, com uma explicação opcional. `None` só na listagem.
    notice: Option<String>,
    resume: Option<String>,
    sort: (SortBy, bool),
    /// Larguras da lista por coluna, para acompanharem a troca de lugar.
    widths: HashMap<columns::Col, f32>,
    show_log: bool,
    log_seen: usize,
    /// Opções de problema abertas no painel de detalhes.
    show_trouble: bool,
}

impl Gui {
    pub fn new(ctx: &egui::Context, resume: bool, installer: Option<PathBuf>) -> Self {
        let root = sys::data_dir();
        let (settings, warning) = root.as_ref().map(|r| Settings::load(r)).unwrap_or_default();
        let (tx, requests) = channel();
        tray::listen(ctx, tx);
        let mut gui = Gui {
            root,
            tab: Tab::Apps,
            category: Tab::Apps,
            apps: Vec::new(),
            features: None,
            filter: String::new(),
            field: Field::All,
            about: false,
            filters: filters::Filters::default(),
            drives: Vec::new(),
            usage: None,
            icons: HashMap::new(),
            sizes: HashMap::new(),
            media: None,
            selected: None,
            blockers: Vec::new(),
            leftovers: None,
            backup: settings.default_backup,
            backups: Vec::new(),
            // Aberto pelo menu do Explorer, a janela precisa aparecer.
            start_hidden: settings.start_minimized && installer.is_none() && !resume,
            settings,
            autostart: false,
            tray: None,
            requests,
            quitting: false,
            monitor_name: String::new(),
            monitor_job: None,
            confirm: None,
            no_focused: false,
            log: Vec::new(),
            busy: None,
            notice: None,
            resume: resume.then(sys::take_pending).flatten(),
            sort: (SortBy::Name, false),
            widths: HashMap::new(),
            show_log: false,
            log_seen: 0,
            show_trouble: false,
        };
        theme::install(ctx);
        apply_theme(ctx, gui.settings.theme);
        gui.log.extend(warning);
        gui.apply_tray();
        gui.reload(ctx);
        if let Some(path) = installer {
            gui.tab = Tab::Monitor;
            gui.monitor_installer(ctx, Some(path));
        }
        gui
    }

    /// `None` abre o seletor de arquivo. Tudo fora da thread da janela.
    fn monitor_installer(&mut self, ctx: &egui::Context, installer: Option<PathBuf>) {
        let Ok(root) = self.root.clone() else { return };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let chosen = installer.or_else(|| {
                rfd::FileDialog::new()
                    .set_title("Escolha o instalador a monitorar")
                    .add_filter("Instaladores", &["exe", "msi"])
                    .pick_file()
            });
            let result = chosen.map_or(Ok(None), |path| monitor::run_installer(&root, &path));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.monitor_job = Some(rx);
    }

    fn start_media(&mut self, ctx: &egui::Context) {
        let apps: Vec<App> = self.apps.clone();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            load_media(apps, |media| {
                let delivered = tx.send(media).is_ok();
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                delivered
            })
        });
        self.media = Some(rx);
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        if let Some(leftovers) = &mut self.leftovers
            && let Some(rx) = &leftovers.measuring
        {
            loop {
                match rx.try_recv() {
                    Ok((path, kb)) => {
                        leftovers.sizes.insert(path, kb);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        leftovers.measuring = None;
                        break;
                    }
                }
            }
        }
        if let Some(rx) = &self.media {
            loop {
                match rx.try_recv() {
                    Ok(Media::Icon(id, icon)) => {
                        let image = egui::ColorImage::from_rgba_unmultiplied([icon.width, icon.height], &icon.rgba);
                        let texture = ctx.load_texture(&id, image, egui::TextureOptions::LINEAR);
                        self.icons.insert(id, texture);
                    }
                    Ok(Media::Usage(usage)) => self.usage = Some(usage),
                    Ok(Media::Size(id, kb)) => {
                        self.sizes.insert(id, kb);
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.media = None;
                        break;
                    }
                }
            }
        }
        if let Some(rx) = &self.monitor_job {
            match rx.try_recv() {
                Ok(result) => {
                    self.monitor_job = None;
                    match result {
                        Ok(Some((name, count))) => {
                            self.log.push(format!("{name}: instalação registrada, {count} itens criados."));
                            if self.busy.is_none() {
                                self.reload(ctx);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => self.log.push(format!("Falha: {e}")),
                    }
                }
                Err(TryRecvError::Disconnected) => self.monitor_job = None,
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// Declarado pelo programa ou, na falta, medido na pasta.
    fn size_kb(&self, app: &App) -> Option<u64> {
        app.size_kb.or_else(|| self.sizes.get(&app.id).copied())
    }

    /// Tamanho em texto; "~" quando foi medido na pasta, e não declarado.
    fn size_of(&self, app: &App) -> String {
        match app.size_kb {
            Some(kb) => size_text(kb),
            None => self.sizes.get(&app.id).map(|kb| format!("~{}", size_text(*kb))).unwrap_or_default(),
        }
    }

    fn confirm_uninstall(&mut self, app: App) {
        let mut text = format!("Executar o desinstalador de \"{}\"? Isso não pode ser desfeito.", app.name);
        if app.source == Source::Store {
            text.push_str(" Os dados locais deste app da Store serão apagados e a quarentena não os recupera.");
        }
        self.confirm = Some((text, Pending::Uninstall(app)));
    }

    fn confirm_forced(&mut self, app: App) {
        let text = format!(
            "Pular o desinstalador e procurar os restos de \"{}\"? Use quando ele está quebrado. O risco de falso positivo é maior: revise cada item.",
            app.name
        );
        self.confirm = Some((text, Pending::Forced(app)));
    }

    /// Pelo Explorer, para o navegador ou a janela da pasta não herdarem a elevação.
    fn open_in_explorer(&mut self, target: impl AsRef<std::ffi::OsStr>) {
        let mut explorer = std::process::Command::new(sys::windir().join("explorer.exe"));
        if let Err(e) = explorer.arg(target).spawn() {
            self.log.push(format!("Não abriu: {e}"));
        }
    }

    fn select(&mut self, id: String) {
        self.selected = Some(id);
        self.blockers.clear();
    }

    fn run_row_action(&mut self, ctx: &egui::Context, action: RowAction, app: App) {
        match action {
            RowAction::Details => self.select(app.id),
            RowAction::Uninstall => self.confirm_uninstall(app),
            RowAction::Preview => self.preview(ctx, app),
            RowAction::Blockers => {
                // O resultado aparece no painel do programa.
                self.select(app.id.clone());
                self.show_trouble = true;
                self.check_blockers(ctx, app);
            }
            RowAction::Forced => self.confirm_forced(app),
            // Só pasta: o caminho vem do registro, e o Explorer executaria um arquivo.
            RowAction::OpenFolder => {
                if let Some(dir) = app.location.filter(|d| d.is_dir()) {
                    self.open_in_explorer(dir);
                }
            }
            RowAction::OpenSite => self.open_in_explorer(app.website),
            RowAction::CopyName => ctx.copy_text(app.name),
        }
    }

    fn work(&mut self, ctx: &egui::Context, label: &str, job: impl FnOnce() -> Update + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
        self.busy = Some((label.into(), rx));
        self.notice = Some(String::new());
    }

    fn reload(&mut self, ctx: &egui::Context) {
        self.work(ctx, "Listando programas…", || {
            let (apps, warning) = inventory::all_apps();
            let letters: BTreeSet<char> =
                apps.iter().filter_map(|a| a.location.as_deref().and_then(sys::drive_letter)).collect();
            let drives = letters.into_iter().map(|d| (d, sys::drive_name(d))).collect();
            Box::new(move |gui, ctx| {
                let gui_ctx = ctx.clone();
                gui.apps = apps;
                gui.drives = drives;
                gui.log.extend(warning);
                gui.start_media(&gui_ctx);
                if let Some(id) = gui.resume.take() {
                    if let Some(app) = gui.apps.iter().find(|a| a.id == id) {
                        gui.tab = if app.source == Source::Store { Tab::Store } else { Tab::Apps };
                        gui.category = gui.tab;
                        gui.selected = Some(id);
                        gui.log.push("Computador reiniciado. Tente desinstalar o programa selecionado de novo.".into());
                    } else {
                        gui.log.push("Após o reinício, o programa não está mais instalado.".into());
                    }
                }
            })
        });
        self.notice = None;
    }

    fn others(&self, app: &App) -> Vec<App> {
        self.apps.iter().filter(|a| a.id != app.id).cloned().collect()
    }

    fn selected_app(&self) -> Option<App> {
        self.apps.iter().find(|a| Some(&a.id) == self.selected.as_ref()).cloned()
    }

    fn show_leftovers(&mut self, ctx: &egui::Context, app: App, items: Vec<Residue>, preview: bool) {
        let paths: Vec<PathBuf> = items
            .iter()
            .filter_map(|r| match &r.target {
                Target::Path(path) => Some(path.clone()),
                _ => None,
            })
            .collect();
        // Uma nova varredura descarta o receptor, e a medição anterior para no próximo envio.
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for path in paths {
                let kb = media::path_size_kb(&path);
                if tx.send((path, kb)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        let mut items: Vec<_> = items.into_iter().map(|r| (r, false)).collect();
        mark_recommended(&mut items);
        self.leftovers = Some(Leftovers { app, items, preview, sizes: HashMap::new(), measuring: Some(rx) });
        self.tab = Tab::Leftovers;
    }

    fn check_blockers(&mut self, ctx: &egui::Context, app: App) {
        let others = self.others(&app);
        self.work(ctx, "Verificando bloqueios…", move || {
            let result = scan::location(&app, &others).map(|(dir, _)| blockers::find(&dir));
            Box::new(move |gui, _| match result {
                Some(Ok(found)) => {
                    if found.is_empty() {
                        gui.log.push(format!("{}: nenhum bloqueio encontrado.", app.name));
                    }
                    gui.show_trouble |= !found.is_empty();
                    gui.blockers = found;
                }
                Some(Err(e)) => gui.log.push(format!("Falha ao verificar: {e}")),
                None => gui.log.push("Sem pasta de instalação conhecida; não há como verificar bloqueios.".into()),
            })
        });
    }

    fn scan_app(&mut self, ctx: &egui::Context, app: App, run_uninstaller: bool) {
        if let Err(e) = app.ensure_removable() {
            self.log.push(e);
            return;
        }
        let hint = run_uninstaller.then(|| {
            format!(
                "A janela do desinstalador de \"{}\" pode demorar alguns segundos para abrir. Não é preciso clicar de novo; se ela não aparecer, olhe a barra de tarefas.",
                app.name
            )
        });
        let others = self.others(&app);
        let root = self.root.clone().ok();
        let label = if run_uninstaller { "Executando o desinstalador…" } else { "Procurando resíduos…" };
        self.work(ctx, label, move || {
            let (outcome, items) = if run_uninstaller {
                let (o, items) = uninstall::uninstall_and_scan(&app, &others);
                (Some(o), items)
            } else {
                (None, Some(scan::scan(&app, &others)))
            };
            let items = items.map(|mut items| {
                if let Some(root) = &root {
                    monitor::merge(root, &app, &others, &mut items);
                }
                items
            });
            let blocked = match (&outcome, scan::location(&app, &others)) {
                (Some(o), Some((dir, _))) if !o.allows_scan() => blockers::find(&dir).unwrap_or_default(),
                _ => Vec::new(),
            };
            Box::new(move |gui, ctx| {
                if let Some(o) = &outcome {
                    gui.log.push(format!("{}: {}", app.name, o.advice()));
                }
                // Desinstalação barrada: leva ao programa, onde estão as soluções.
                if items.is_none() && !blocked.is_empty() {
                    gui.tab = if app.source == Source::Store { Tab::Store } else { Tab::Apps };
                    gui.category = gui.tab;
                    gui.selected = Some(app.id.clone());
                    gui.show_trouble = true;
                }
                gui.blockers = blocked;
                if let Some(items) = items {
                    gui.show_leftovers(ctx, app, items, false);
                    if run_uninstaller {
                        gui.reload(ctx);
                    }
                }
            })
        });
        if let Some(hint) = hint {
            self.notice = Some(hint);
        }
    }

    fn preview(&mut self, ctx: &egui::Context, app: App) {
        let others = self.others(&app);
        let root = self.root.clone().ok();
        self.work(ctx, "Procurando resíduos…", move || {
            let mut items = scan::scan(&app, &others);
            if let Some(root) = &root {
                monitor::merge(root, &app, &others, &mut items);
            }
            Box::new(move |gui, ctx| gui.show_leftovers(ctx, app, items, true))
        });
    }

    fn remove_selected(&mut self, ctx: &egui::Context) {
        let (Some(Leftovers { app, items, preview: false, .. }), Ok(root)) = (&self.leftovers, &self.root) else { return };
        let targets: Vec<_> = items.iter().filter(|i| i.1).map(|i| i.0.target.clone()).collect();
        // Só exige o local da quarentena se ela for usada.
        let root = if self.backup.quarantines() { self.settings.quarantine_root(root) } else { Ok(root.clone()) };
        let root = match root {
            Ok(root) => root,
            Err(e) => return self.log.push(format!("Falha: {e}")),
        };
        let (app, others, mode) = (app.clone(), self.others(app), self.backup);
        self.work(ctx, "Removendo…", move || {
            let result = remove::remove(&targets, &others, mode, &root, &app.name);
            Box::new(move |gui, ctx| match result {
                Ok(log) => {
                    gui.log.extend(log);
                    gui.leftovers = None;
                    gui.tab = Tab::Apps;
                    gui.reload(ctx);
                }
                Err(e) => gui.log.push(e),
            })
        });
    }

    fn resolve(&mut self, ctx: &egui::Context, action: Action, force: bool) {
        let Ok(data) = self.root.clone() else { return };
        let root = match self.settings.quarantine_root(&data) {
            Ok(root) => root,
            Err(e) => return self.log.push(format!("Falha: {e}")),
        };
        let app = self.selected_app();
        self.work(ctx, "Aplicando solução…", move || {
            let result = blockers::resolve(&action, force, &root);
            // Dá tempo de o programa fechar antes de verificar de novo.
            std::thread::sleep(std::time::Duration::from_secs(2));
            Box::new(move |gui, ctx| {
                gui.log.push(result.unwrap_or_else(|e| format!("Falha: {e}")));
                gui.blockers.clear();
                if let Some(app) = app {
                    gui.check_blockers(ctx, app);
                }
            })
        });
    }

    fn execute(&mut self, ctx: &egui::Context, pending: Pending) {
        match pending {
            Pending::Uninstall(app) => self.scan_app(ctx, app, true),
            Pending::Forced(app) => self.scan_app(ctx, app, false),
            Pending::Remove => self.remove_selected(ctx),
            Pending::Kill(action) => self.resolve(ctx, action, true),
            Pending::Resolve(action) => self.resolve(ctx, action, false),
            Pending::DiscardMonitor => {
                if let Ok(root) = &self.root {
                    match monitor::cancel(root) {
                        Ok(()) => self.monitor_job = None,
                        Err(e) => self.log.push(e),
                    }
                }
            }
            Pending::Reboot(id) => {
                if let Err(e) = sys::reboot_and_resume(&id) {
                    self.log.push(e);
                } else {
                    self.log.push("Reiniciando em 30 s. Para cancelar: shutdown /a".into());
                }
            }
            Pending::Feature { name, enable } => {
                self.work(ctx, "Alterando o recurso do Windows…", move || {
                    let result = features::set(&name, enable);
                    Box::new(move |gui, ctx| {
                        let done = if enable { "ativado" } else { "desativado" };
                        gui.log.push(match result {
                            Ok(true) => format!("{name}: {done}. Reinicie o computador para concluir."),
                            Ok(false) => format!("{name}: {done}."),
                            Err(e) => format!("{name}: falha: {e}"),
                        });
                        gui.load_features(ctx);
                    })
                });
            }
            Pending::Purge(root, id) => {
                if let Err(e) = remove::purge(&root, &id) {
                    self.log.push(e);
                }
                self.refresh_backups();
            }
        }
    }

    fn switch_tab(&mut self, tab: Tab) {
        if tab == self.tab {
            return;
        }
        // Seleção e busca de uma categoria não valem na outra; voltar à mesma as mantém.
        if matches!(tab, Tab::Apps | Tab::Store) && tab != self.category {
            self.selected = None;
            self.blockers.clear();
        }
        if (tab == Tab::Features) != (self.tab == Tab::Features) {
            self.filter.clear();
        }
        self.tab = tab;
        if tab.is_category() {
            self.category = tab;
        }
        if tab == Tab::Backups {
            self.refresh_backups();
        }
    }

    fn refresh_backups(&mut self) {
        if let Ok(root) = &self.root {
            self.backups = remove::list_all(&self.settings.quarantine_roots(root));
        }
    }

    /// Janela e bandeja: roda mesmo com a janela escondida.
    fn window_requests(&mut self, ctx: &egui::Context) {
        let send = |command| ctx.send_viewport_cmd(command);
        let show = || {
            send(egui::ViewportCommand::Visible(true));
            send(egui::ViewportCommand::Minimized(false));
            send(egui::ViewportCommand::Focus);
        };
        while let Ok(request) = self.requests.try_recv() {
            match request {
                tray::Request::Show => show(),
                tray::Request::Quit if self.busy.is_some() => {
                    show();
                    self.log.push("Há um trabalho em andamento; saia quando ele terminar.".into());
                }
                tray::Request::Quit => {
                    self.quitting = true;
                    send(egui::ViewportCommand::Close);
                }
            }
        }
        let (closing, minimized) = ctx.input(|i| (i.viewport().close_requested(), i.viewport().minimized));
        // Sem o ícone não se esconde nada: a janela ficaria sem como voltar.
        // O `eframe` mostra a janela depois do primeiro quadro, o que desfaria o pedido feito antes.
        if self.start_hidden && ctx.cumulative_pass_nr() == 0 {
            ctx.request_repaint();
        } else if std::mem::take(&mut self.start_hidden) {
            if self.tray.is_some() && self.settings.minimize_to_tray {
                send(egui::ViewportCommand::Visible(false));
            } else {
                send(egui::ViewportCommand::Minimized(true));
            }
        } else if self.tray.is_some() {
            if closing && self.settings.close_to_tray && !self.quitting {
                send(egui::ViewportCommand::CancelClose);
                send(egui::ViewportCommand::Visible(false));
            } else if minimized == Some(true) && self.settings.minimize_to_tray {
                send(egui::ViewportCommand::Visible(false));
                send(egui::ViewportCommand::Minimized(false));
            }
        }
    }

    fn load_features(&mut self, ctx: &egui::Context) {
        self.work(ctx, "Consultando os recursos do Windows…", || {
            let result = features::list();
            Box::new(move |gui, _| match result {
                Ok(list) => gui.features = Some(list),
                Err(e) => {
                    gui.features = Some(Vec::new());
                    gui.log.push(format!("Recursos não listados: {e}"));
                }
            })
        });
    }
}

impl eframe::App for Gui {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.window_requests(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut reply = None;
        if self.confirm.is_some() {
            ctx.input_mut(|i| {
                reply = answer(&i.events, self.no_focused);
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
            });
        }
        if let Some((_, rx)) = &self.busy
            && let Ok(update) = rx.try_recv()
        {
            self.busy = None;
            update(self, &ctx);
        }
        self.poll_background(&ctx);
        if self.tab == Tab::Features && self.features.is_none() && self.busy.is_none() {
            self.load_features(&ctx);
        }
        let idle = self.busy.is_none();

        let top = theme::page(ui, egui::Margin::symmetric(theme::EDGE, theme::ITEM));
        egui::Panel::top("topo").frame(top).show(ui, |ui| {
            ui.add_enabled_ui(self.confirm.is_none(), |ui| self.navigation(ui));
        });
        let bottom = theme::page(ui, egui::Margin::symmetric(theme::EDGE, theme::ITEM));
        egui::Panel::bottom("registro").frame(bottom).show(ui, |ui| self.status_bar(ui));
        if self.tab.is_category() {
            let side = theme::page(ui, egui::Margin::symmetric(theme::ITEM, theme::BLOCK));
            let panel = egui::Panel::left("categorias").resizable(false).exact_size(SIDEBAR);
            panel.frame(side).show(ui, |ui| {
                ui.add_enabled_ui(self.confirm.is_none(), |ui| self.categories(ui));
            });
        }

        let center = theme::page(ui, egui::Margin::symmetric(theme::EDGE, theme::BLOCK));
        egui::CentralPanel::default().frame(center).show(ui, |ui| {
            ui.add_enabled_ui(idle && self.confirm.is_none(), |ui| match self.tab {
                Tab::Apps | Tab::Store => self.apps_tab(ui),
                Tab::Features => self.features_tab(ui),
                Tab::Leftovers => self.leftovers_tab(ui),
                Tab::Backups => self.backups_tab(ui),
                Tab::Monitor => self.monitor_tab(ui),
                Tab::Settings => self.settings_tab(ui),
            });
        });

        // Sem botão e sem fechar com Esc: some sozinho quando o trabalho termina.
        if let (Some((label, _)), Some(hint)) = (&self.busy, &self.notice) {
            let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(24));
            egui::Modal::new(egui::Id::unique("aguarde")).frame(frame).show(&ctx, |ui| {
                ui.set_width(380.0);
                ui.vertical_centered(|ui| {
                    ui.add(egui::Spinner::new().size(36.0));
                    ui.label(egui::RichText::new(label).heading());
                    if !hint.is_empty() {
                        ui.add(egui::Label::new(hint).wrap());
                    }
                });
            });
        }

        if self.about {
            self.about_dialog(&ctx);
        }

        if let Some((text, pending)) = self.confirm.clone() {
            let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(24));
            let modal = egui::Modal::new(egui::Id::unique("confirmar")).frame(frame).show(&ctx, |ui| {
                ui.set_width(420.0);
                ui.label(egui::RichText::new(pending.title()).heading());
                ui.add_space(4.0);
                ui.add(egui::Label::new(&text).wrap());
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let no = ui.add(egui::Button::new("Não (Esc)").min_size(egui::vec2(110.0, 34.0)));
                    let yes = theme::danger(ui, "Sim (Enter)", 110.0);
                    (yes.clicked(), no.clicked(), no.has_focus())
                })
                .inner
            });
            let (yes, no, no_focused) = modal.inner;
            self.no_focused = no_focused;
            if yes || reply == Some(true) {
                self.confirm = None;
                self.execute(&ctx, pending);
            } else if no || reply == Some(false) || modal.should_close() {
                self.confirm = None;
            }
            if self.confirm.is_none() {
                self.no_focused = false;
            }
        }
    }
}

impl Gui {
    /// Os dados vêm do `Cargo.toml`; campo vazio não aparece.
    fn about_dialog(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(24));
        let modal = egui::Modal::new(egui::Id::unique("sobre")).frame(frame).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(theme::title(concat!("TraceWipe ", env!("CARGO_PKG_VERSION"))).size(20.0));
            ui.label("Desinstalador para Windows que também procura o que o desinstalador deixa para trás.");
            ui.add_space(f32::from(theme::BLOCK));
            for (label, value) in [("Autor", env!("CARGO_PKG_AUTHORS")), ("Licença", env!("CARGO_PKG_LICENSE"))] {
                if !value.is_empty() {
                    ui.label(format!("{label}: {value}"));
                }
            }
            let repository = env!("CARGO_PKG_REPOSITORY");
            if web_url(repository) && ui.link(repository).clicked() {
                self.open_in_explorer(repository);
            }
            ui.add_space(f32::from(theme::BLOCK));
            let note = "Nem todo rastro é encontrado: revise cada item antes de remover. \
                        Fornecido como está, sem garantia.";
            ui.label(egui::RichText::new(note).small().weak());
            if let Ok(root) = &self.root {
                let data = format!("Backups e monitoramentos: {}", root.display());
                ui.add(egui::Label::new(egui::RichText::new(data).small().weak()).wrap());
            }
            ui.add_space(f32::from(theme::BLOCK));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.button("Fechar").clicked()).inner
        });
        if modal.inner || modal.should_close() {
            self.about = false;
        }
    }

    /// Barra lateral de "App": um botão grande por categoria.
    fn categories(&mut self, ui: &mut egui::Ui) {
        for (tab, glyph, name, hint) in [
            (Tab::Apps, theme::APPS, "Normais", "Programas instalados no Windows"),
            (Tab::Store, theme::STORE, "Microsoft Store", "Apps da Microsoft Store"),
            (Tab::Features, theme::FEATURES, "Recursos do Windows", "Ativar ou desativar recursos opcionais"),
        ] {
            let selected = self.tab == tab;
            let button = egui::Button::selectable(selected, theme::icon(glyph, 24.0))
                .frame_when_inactive(selected)
                .min_size(egui::Vec2::splat(SIDEBAR - 2.0 * f32::from(theme::ITEM)));
            let response = ui.add(button);
            // Sem isto o leitor de tela só receberia o glifo.
            let enabled = ui.is_enabled();
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, name)
            });
            if response.on_hover_text(format!("{name}\n{hint}")).clicked() {
                self.switch_tab(tab);
            }
        }
    }

    /// Abas principais.
    fn navigation(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(theme::title("TraceWipe").size(17.0));
            ui.add_space(16.0);
            let leftovers = match &self.leftovers {
                Some(l) if !l.items.is_empty() => format!("Resíduos ({})", l.items.len()),
                _ => "Resíduos".to_string(),
            };
            let tabs = [
                (self.category, "App".to_string(), self.tab.is_category()),
                (Tab::Leftovers, leftovers, self.tab == Tab::Leftovers),
                (Tab::Backups, "Backups".to_string(), self.tab == Tab::Backups),
                (Tab::Monitor, "Monitor".to_string(), self.tab == Tab::Monitor),
            ];
            for (tab, name, selected) in tabs {
                let button = egui::Button::selectable(selected, theme::title(name).size(15.0))
                    .frame_when_inactive(selected)
                    .min_size(egui::vec2(72.0, 34.0));
                if ui.add(button).clicked() {
                    self.switch_tab(tab);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Sobre").clicked() {
                    self.about = true;
                }
                let selected = self.tab == Tab::Settings;
                let settings = egui::Button::selectable(selected, "Configurações").frame_when_inactive(true);
                if ui.add(settings).clicked() {
                    self.open_settings();
                }
            });
        });
        if !sys::is_admin() {
            ui.colored_label(ui.visuals().warn_fg_color, "Sem privilégios de administrador: várias operações vão falhar.");
        }
        if let Err(e) = &self.root {
            ui.colored_label(ui.visuals().error_fg_color, format!("Sem pasta de dados: {e}"));
        }
        ui.add_space(4.0);
    }

    /// Uma linha com o que está acontecendo; o histórico abre sob demanda ou quando há várias novidades ou falha.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let new = &self.log[self.log_seen.min(self.log.len())..];
        if new.len() > 1 || new.iter().any(|line| line.to_lowercase().contains("falha")) {
            self.show_log = true;
        }
        self.log_seen = self.log.len();

        if self.show_log && !self.log.is_empty() {
            egui::ScrollArea::vertical().max_height(130.0).auto_shrink([false, true]).stick_to_bottom(true).show(ui, |ui| {
                for line in &self.log {
                    ui.label(line);
                }
            });
            ui.separator();
        }
        ui.horizontal(|ui| {
            if !self.log.is_empty() {
                let text = if self.show_log { "Ocultar histórico" } else { "Histórico" };
                if ui.button(text).clicked() {
                    self.show_log = !self.show_log;
                }
            }
            if let Some((label, _)) = &self.busy {
                ui.spinner();
                ui.label(label);
            } else if let Some(line) = self.log.last() {
                if !self.show_log {
                    ui.add(egui::Label::new(line).wrap());
                }
            } else {
                ui.label(egui::RichText::new("Pronto").weak());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracewipe::scan::Confidence;

    fn key(key: egui::Key, repeat: bool) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat, modifiers: egui::Modifiers::NONE }
    }

    #[test]
    fn enter_confirms_and_escape_refuses() {
        assert_eq!(answer(&[key(egui::Key::Enter, false)], false), Some(true));
        assert_eq!(answer(&[key(egui::Key::Escape, false)], false), Some(false));
        assert_eq!(answer(&[key(egui::Key::Enter, false)], true), Some(false));
        // Enter segurado desde o botão que abriu a pergunta não confirma.
        assert_eq!(answer(&[key(egui::Key::Enter, true)], false), None);
        assert_eq!(answer(&[], false), None);
    }

    #[test]
    fn a_folder_holding_kept_items_is_never_bulk_marked() {
        let item = |path: &str, keep| {
            let residue = Residue {
                target: Target::Path(path.into()),
                evidence: String::new(),
                confidence: Confidence::High,
                user_data: false,
                keep,
            };
            (residue, false)
        };
        let mut items = [item(r"D:\A\X", false), item(r"d:\a\x\Projeto", true), item(r"D:\A\Y", false)];
        mark_all(&mut items);
        assert!(!items[0].1 && !items[1].1 && items[2].1);
        mark_recommended(&mut items);
        assert!(!items[0].1 && items[2].1);
        assert!(endangered(&items).is_empty());
        // Marcada à mão, a pasta de cima leva o projeto: a confirmação precisa citá-lo.
        items[0].1 = true;
        assert_eq!(endangered(&items).len(), 1);
    }

    #[test]
    fn marked_size_skips_nested_and_unmarked_items() {
        let item = |path: &str, marked| {
            let residue = Residue {
                target: Target::Path(path.into()),
                evidence: String::new(),
                confidence: Confidence::High,
                user_data: false,
                keep: false,
            };
            (residue, marked)
        };
        let mut items = [item(r"D:\A\App", true), item(r"D:\A\App\cache", true), item(r"D:\A\Outro", false)];
        let mut sizes = HashMap::from([(PathBuf::from(r"D:\A\App"), 10), (r"D:\A\App\cache".into(), 4)]);
        assert_eq!(marked_kb(&items, &sizes), (10, false));
        items[0].1 = false;
        items[2].1 = true;
        assert_eq!(marked_kb(&items, &sizes), (4, true));
        sizes.insert(r"D:\A\Outro".into(), 1);
        assert_eq!(marked_kb(&items, &sizes), (5, false));
        items[0] = item(r"d:\a\outro", true);
        sizes.insert(r"d:\a\outro".into(), 1);
        items[1].1 = false;
        assert_eq!(marked_kb(&items, &sizes), (1, false));
    }

    #[test]
    fn sorting_keeps_unknown_values_last() {
        let app = |name: &str, date: &str| App { name: name.into(), install_date: date.into(), ..App::default() };
        let apps = [app("b", "2026-01-02"), app("A", ""), app("c", "2025-12-31")];
        let order = |by, descending| {
            let mut shown: Vec<&App> = apps.iter().collect();
            sort_apps(&mut shown, by, descending, |a| (a.name != "c").then_some(a.name.len() as u64));
            shown.iter().map(|a| a.name.as_str()).collect::<String>()
        };
        assert_eq!(order(SortBy::Name, false), "Abc");
        assert_eq!(order(SortBy::Date, false), "cbA");
        assert_eq!(order(SortBy::Date, true), "bcA");
        assert_eq!(order(SortBy::Size, false).chars().last(), Some('c'));
    }
}
