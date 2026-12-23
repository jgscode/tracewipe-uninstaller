//! Janela do LimpaTotal. Tudo que demora roda em outra thread e devolve uma atualização de estado.
use eframe::egui;
use limpatotal::blockers::{self, Action, Blocker};
use limpatotal::features::{self, Feature, State};
use egui_extras::{Column, TableBuilder};
use limpatotal::inventory::{self, App, Field, Source};
use limpatotal::remove::{self, Backup};
use limpatotal::scan::{self, Confidence, Residue};
use limpatotal::{media, monitor, protect, shell, sys, uninstall};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

type Update = Box<dyn FnOnce(&mut Gui, &egui::Context) + Send>;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Apps,
    Store,
    Features,
    Leftovers,
    Backups,
    Monitor,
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
}

/// `Ok(Some)` = concluído sozinho; `Ok(None)` = nada a informar.
type MonitorResult = Result<Option<(String, usize)>, String>;

struct Leftovers {
    app: App,
    items: Vec<(Residue, bool)>,
    /// Varredura antes de desinstalar: somente leitura.
    preview: bool,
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

#[derive(Clone)]
enum Pending {
    Uninstall(App),
    Forced(App),
    Remove,
    Kill(Action),
    Reboot(String),
    Purge(String),
    Feature { name: String, enable: bool },
    /// Fechar um programa ou desativar um item de inicialização.
    Resolve(Action),
    DiscardMonitor,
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
    icons: HashMap<String, egui::TextureHandle>,
    sizes: HashMap<String, u64>,
    media: Option<Receiver<Media>>,
    selected: Option<String>,
    blockers: Vec<Blocker>,
    leftovers: Option<Leftovers>,
    backup: Backup,
    backups: Vec<(String, String, usize)>,
    monitor_name: String,
    /// Instalador em execução (ou seletor de arquivo aberto).
    monitor_job: Option<Receiver<MonitorResult>>,
    confirm: Option<(String, Pending)>,
    no_focused: bool,
    log: Vec<String>,
    busy: Option<(String, Receiver<Update>)>,
    resume: Option<String>,
}

impl Gui {
    pub fn new(ctx: &egui::Context, resume: bool, installer: Option<PathBuf>) -> Self {
        let mut gui = Gui {
            root: sys::data_dir(),
            tab: Tab::Apps,
            category: Tab::Apps,
            apps: Vec::new(),
            features: None,
            filter: String::new(),
            field: Field::All,
            icons: HashMap::new(),
            sizes: HashMap::new(),
            media: None,
            selected: None,
            blockers: Vec::new(),
            leftovers: None,
            backup: Backup::Quarantine,
            backups: Vec::new(),
            monitor_name: String::new(),
            monitor_job: None,
            confirm: None,
            no_focused: false,
            log: Vec::new(),
            busy: None,
            resume: resume.then(sys::take_pending).flatten(),
        };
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
        if let Some(rx) = &self.media {
            loop {
                match rx.try_recv() {
                    Ok(Media::Icon(id, icon)) => {
                        let image = egui::ColorImage::from_rgba_unmultiplied([icon.width, icon.height], &icon.rgba);
                        let texture = ctx.load_texture(&id, image, egui::TextureOptions::LINEAR);
                        self.icons.insert(id, texture);
                    }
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

    fn work(&mut self, ctx: &egui::Context, label: &str, job: impl FnOnce() -> Update + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
        self.busy = Some((label.into(), rx));
    }

    fn reload(&mut self, ctx: &egui::Context) {
        self.work(ctx, "Listando programas…", || {
            let (apps, warning) = inventory::all_apps();
            Box::new(move |gui, ctx| {
                let gui_ctx = ctx.clone();
                gui.apps = apps;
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
    }

    fn others(&self, app: &App) -> Vec<App> {
        self.apps.iter().filter(|a| a.id != app.id).cloned().collect()
    }

    fn selected_app(&self) -> Option<App> {
        self.apps.iter().find(|a| Some(&a.id) == self.selected.as_ref()).cloned()
    }

    fn show_leftovers(&mut self, app: App, items: Vec<Residue>, preview: bool) {
        let items = items.into_iter().map(|r| (r.clone(), r.preselected())).collect();
        self.leftovers = Some(Leftovers { app, items, preview });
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
                    gui.blockers = found;
                }
                Some(Err(e)) => gui.log.push(format!("Falha ao verificar: {e}")),
                None => gui.log.push("Sem pasta de instalação conhecida; não há como verificar bloqueios.".into()),
            })
        });
    }

    fn scan_app(&mut self, ctx: &egui::Context, app: App, run_uninstaller: bool) {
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
                gui.blockers = blocked;
                if let Some(items) = items {
                    gui.show_leftovers(app, items, false);
                    if run_uninstaller {
                        gui.reload(ctx);
                    }
                }
            })
        });
    }

    fn preview(&mut self, ctx: &egui::Context, app: App) {
        let others = self.others(&app);
        let root = self.root.clone().ok();
        self.work(ctx, "Procurando resíduos…", move || {
            let mut items = scan::scan(&app, &others);
            if let Some(root) = &root {
                monitor::merge(root, &app, &others, &mut items);
            }
            Box::new(move |gui, _| gui.show_leftovers(app, items, true))
        });
    }

    fn remove_selected(&mut self, ctx: &egui::Context) {
        let (Some(Leftovers { app, items, preview: false }), Ok(root)) = (&self.leftovers, &self.root) else { return };
        let targets: Vec<_> = items.iter().filter(|i| i.1).map(|i| i.0.target.clone()).collect();
        let (app, others, mode, root) = (app.clone(), self.others(app), self.backup, root.clone());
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
        let Ok(root) = self.root.clone() else { return };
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
            Pending::Purge(id) => {
                if let Ok(root) = &self.root {
                    if let Err(e) = remove::purge(root, &id) {
                        self.log.push(e);
                    }
                    self.backups = remove::list_backups(root);
                }
            }
        }
    }

    fn switch_tab(&mut self, tab: Tab) {
        if tab == self.tab {
            return;
        }
        // Seleção e busca de uma categoria não valem na outra.
        if matches!(tab, Tab::Apps | Tab::Store) {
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
        if let (Tab::Backups, Ok(root)) = (tab, &self.root) {
            self.backups = remove::list_backups(root);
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

    fn features_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let by = ui.label("Buscar:");
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("nome do recurso")).labelled_by(by.id);
            if ui.button("Atualizar").clicked() {
                self.load_features(&ctx);
            }
        });
        let Some(list) = &self.features else { return };
        let query = self.filter.trim().to_lowercase();
        let shown: Vec<&Feature> = list
            .iter()
            .filter(|f| f.caption.to_lowercase().contains(&query) || f.name.to_lowercase().contains(&query))
            .collect();
        let enabled = shown.iter().filter(|f| f.state == State::Enabled).count();
        ui.label(format!("{} recursos, {enabled} ativados", shown.len()));
        let mut asked = None;
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            let height = ui.available_height();
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .max_scroll_height(height)
                .column(Column::initial(420.0).at_least(120.0).clip(true))
                .column(Column::initial(330.0).at_least(80.0).clip(true))
                .column(Column::initial(90.0))
                .column(Column::initial(100.0))
                .header(22.0, |mut header| {
                    for title in ["Recurso", "Identificador", "Estado", "Ação"] {
                        header.col(|ui| {
                            ui.strong(title);
                        });
                    }
                })
                .body(|body| {
                    body.rows(24.0, shown.len(), |mut row| {
                        let feature = shown[row.index()];
                        for text in [feature.caption.as_str(), &feature.name, feature.state.label()] {
                            row.col(|ui| {
                                ui.label(text);
                            });
                        }
                        row.col(|ui| {
                            let button = match feature.state {
                                State::Enabled => Some(("Desativar", false)),
                                State::Disabled => Some(("Ativar", true)),
                                State::Absent => None,
                            };
                            if let Some((label, enable)) = button
                                && ui.button(label).clicked()
                            {
                                asked = Some((feature.caption.clone(), feature.name.clone(), enable));
                            }
                        });
                    });
                });
        });
        if let Some((caption, name, enable)) = asked {
            let text = if enable {
                format!("Ativar o recurso \"{caption}\"?")
            } else {
                format!("Desativar o recurso \"{caption}\"? Outros programas podem depender dele, inclusive este app. Dá para reativar depois nesta aba.")
            };
            self.confirm = Some((text, Pending::Feature { name, enable }));
        }
    }

    fn apps_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let by = ui.label("Buscar por:");
            egui::ComboBox::from_id_salt("campo")
                .selected_text(self.field.label())
                .show_ui(ui, |ui| {
                    for field in Field::ALL {
                        ui.selectable_value(&mut self.field, field, field.label());
                    }
                })
                .response
                .labelled_by(by.id);
            ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("texto a procurar"));
            if ui.button("Atualizar").clicked() {
                self.reload(&ctx);
            }
        });

        if let Some(app) = self.selected_app() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    if let Some(icon) = self.icons.get(&app.id) {
                        ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(32.0, 32.0)));
                    }
                    ui.heading(&app.name);
                });
                let estimated = if app.date_estimated && !app.install_date.is_empty() { " (estimada)" } else { "" };
                let or_dash = |s: String| if s.is_empty() { "—".to_string() } else { s };
                ui.label(format!(
                    "Empresa: {} · Versão: {} · Tamanho: {} · Plataforma: {} · Instalado em: {}{estimated} · Tipo: {:?}",
                    or_dash(app.publisher.clone()),
                    or_dash(app.version.clone()),
                    or_dash(self.size_of(&app)),
                    or_dash(app.platform.clone()),
                    or_dash(app.date_br()),
                    app.source
                ));
                if !app.website.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label("Site:");
                        if !web_url(&app.website) {
                            ui.label(&app.website);
                        } else if ui.link(&app.website).clicked() {
                            let mut explorer = std::process::Command::new(sys::windir().join("explorer.exe"));
                            if let Err(e) = explorer.arg(&app.website).spawn() {
                                self.log.push(format!("Não abriu o site: {e}"));
                            }
                        }
                    });
                }
                if !app.comment.is_empty() {
                    ui.label(format!("Comentário: {}", app.comment));
                }
                if let Some(loc) = &app.location {
                    ui.label(format!("Pasta: {}", loc.display()));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Desinstalar").clicked() {
                        self.confirm_uninstall(app.clone());
                    }
                    if ui.button("Ver resíduos (sem remover)").clicked() {
                        self.preview(&ctx, app.clone());
                    }
                    if app.source != Source::Store && ui.button("Remoção forçada").clicked() {
                        let text = format!(
                            "Pular o desinstalador e procurar os restos de \"{}\"? Use quando ele está quebrado. O risco de falso positivo é maior: revise cada item.",
                            app.name
                        );
                        self.confirm = Some((text, Pending::Forced(app.clone())));
                    }
                    if ui.button("O que está bloqueando?").clicked() {
                        self.check_blockers(&ctx, app.clone());
                    }
                    if ui.button("Reiniciar e tentar de novo").clicked() {
                        let text = "Reiniciar o computador em 30 s e reabrir o LimpaTotal no próximo logon? Salve seu trabalho antes.";
                        self.confirm = Some((text.into(), Pending::Reboot(app.id.clone())));
                    }
                });
                for blocker in self.blockers.clone() {
                    ui.separator();
                    ui.label(&blocker.description);
                    ui.weak(&blocker.suggestion);
                    ui.horizontal(|ui| match &blocker.action {
                        Action::Process { .. } => {
                            if ui.button("Fechar").clicked() {
                                let text = format!("Pedir ao programa que feche? {}", blocker.description);
                                self.confirm = Some((text, Pending::Resolve(blocker.action.clone())));
                            }
                            if ui.button("Encerrar à força").clicked() {
                                let text = "Encerrar o processo sem salvar? Trabalho não salvo será perdido.";
                                self.confirm = Some((text.into(), Pending::Kill(blocker.action.clone())));
                            }
                        }
                        Action::Startup(_) => {
                            if ui.button("Desativar (pode ser desfeito em Backups)").clicked() {
                                let text = format!("Desativar? {}", blocker.description);
                                self.confirm = Some((text, Pending::Resolve(blocker.action.clone())));
                            }
                        }
                        Action::None => {}
                    });
                }
            });
        }

        self.table(ui);
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        let store = self.tab == Tab::Store;
        let shown: Vec<&App> = self
            .apps
            .iter()
            .filter(|a| (a.source == Source::Store) == store && a.matches(self.field, &self.filter))
            .collect();
        ui.label(format!("{} {}", shown.len(), if store { "apps da Store" } else { "programas" }));
        let mut clicked = None;
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            let height = ui.available_height();
            // Rótulos não selecionáveis, para o clique chegar à linha.
            ui.style_mut().interaction.selectable_labels = false;
            let mut table = TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .sense(egui::Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .max_scroll_height(height)
                .column(Column::exact(24.0));
            const COLUMNS: [(&str, f32); 8] = [
                ("Nome", 250.0),
                ("Versão", 110.0),
                ("Empresa", 170.0),
                ("Tamanho", 80.0),
                ("Plataforma", 75.0),
                ("Instalado em", 90.0),
                ("Site", 220.0),
                ("Comentário", 260.0),
            ];
            for (_, width) in COLUMNS {
                table = table.column(Column::initial(width).at_least(50.0).clip(true));
            }
            table
                .header(22.0, |mut header| {
                    header.col(|_| {});
                    for (title, _) in COLUMNS {
                        header.col(|ui| {
                            ui.strong(title);
                        });
                    }
                })
                .body(|body| {
                    body.rows(24.0, shown.len(), |mut row| {
                        let app = shown[row.index()];
                        row.set_selected(self.selected.as_ref() == Some(&app.id));
                        row.col(|ui| {
                            if let Some(icon) = self.icons.get(&app.id) {
                                ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(20.0, 20.0)));
                            }
                        });
                        let date = app.date_br();
                        let date = if app.date_estimated && !date.is_empty() { format!("~{date}") } else { date };
                        // O nome é um item selecionável: acessível por teclado e leitor de tela.
                        row.col(|ui| {
                            if ui.selectable_label(self.selected.as_ref() == Some(&app.id), &app.name).clicked() {
                                clicked = Some(app.id.clone());
                            }
                        });
                        for text in [
                            app.version.clone(),
                            app.publisher.clone(),
                            self.size_of(app),
                            app.platform.clone(),
                            date,
                            app.website.clone(),
                            app.comment.clone(),
                        ] {
                            row.col(|ui| {
                                ui.label(text);
                            });
                        }
                        if row.response().clicked() {
                            clicked = Some(app.id.clone());
                        }
                    });
                });
        });
        if let Some(id) = clicked {
            self.selected = Some(id);
            self.blockers.clear();
        }
    }

    fn leftovers_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(Leftovers { app, items, preview: true }) = &self.leftovers {
            let app = app.clone();
            ui.heading(format!("Prévia de resíduos de {}", app.name));
            ui.label("O programa continua instalado; nada pode ser removido por esta tela.");
            if ui.button("Desinstalar agora").clicked() {
                self.confirm_uninstall(app);
                return;
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (residue, _) in items {
                    ui.label(residue.target.to_string());
                    let personal = if residue.user_data { " · pode ter dados pessoais" } else { "" };
                    ui.weak(format!("      {}{personal}", residue.evidence));
                }
            });
            return;
        }
        let Some(Leftovers { app, items, .. }) = &mut self.leftovers else {
            ui.label("Nenhuma varredura. Escolha um programa em \"App\".");
            return;
        };
        ui.heading(format!("Resíduos de {}", app.name));
        ui.label("Só os itens marcados serão removidos. Dados pessoais e itens duvidosos vêm desmarcados.");
        ui.horizontal_wrapped(|ui| {
            ui.label("Antes de remover:");
            ui.radio_value(&mut self.backup, Backup::Quarantine, "Quarentena do LimpaTotal");
            ui.radio_value(&mut self.backup, Backup::RestorePoint, "Ponto de restauração do Windows");
            ui.radio_value(&mut self.backup, Backup::Both, "Os dois");
        });
        if self.backup == Backup::RestorePoint {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "O ponto de restauração não recupera documentos nem dados em AppData: os arquivos serão apagados de vez.",
            );
        }
        let count = items.iter().filter(|i| i.1).count();
        let personal = items.iter().filter(|i| i.1 && i.0.user_data).count();
        ui.horizontal(|ui| {
            if ui.button("Marcar recomendados").clicked() {
                items.iter_mut().for_each(|i| i.1 = i.0.preselected());
            }
            if ui.button("Desmarcar todos").clicked() {
                items.iter_mut().for_each(|i| i.1 = false);
            }
            if ui.add_enabled(count > 0, egui::Button::new(format!("Remover {count} itens"))).clicked() {
                let mut text = format!("Remover {count} itens de \"{}\"?", app.name);
                if personal > 0 {
                    text.push_str(&format!(" {personal} deles podem conter dados pessoais."));
                }
                if self.backup == Backup::RestorePoint {
                    text.push_str(" Os arquivos NÃO poderão ser recuperados pela quarentena.");
                }
                self.confirm = Some((text, Pending::Remove));
            }
        });
        if items.is_empty() {
            ui.label("Nenhum resíduo encontrado.");
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (residue, marked) in items {
                let confidence = match residue.confidence {
                    Confidence::High => "alta",
                    Confidence::Medium => "média",
                    Confidence::Low => "baixa",
                };
                ui.checkbox(marked, residue.target.to_string());
                let personal = if residue.user_data { " · pode ter dados pessoais" } else { "" };
                ui.weak(format!("      confiança {confidence} · {}{personal}", residue.evidence));
            }
        });
    }

    fn backups_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Ok(root) = self.root.clone() else { return };
        ui.label("Sessões de quarentena. Restaurar não sobrescreve o que já existe.");
        if self.backups.is_empty() {
            ui.label("Nenhuma sessão.");
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (id, label, count) in self.backups.clone() {
                ui.horizontal(|ui| {
                    ui.label(format!("{label} — {count} itens"));
                    if ui.button("Restaurar").clicked() {
                        let (root, id) = (root.clone(), id.clone());
                        self.work(&ctx, "Restaurando…", move || {
                            let result = remove::restore(&root, &id);
                            Box::new(move |gui, ctx| {
                                match result {
                                    Ok(log) => gui.log.extend(log),
                                    Err(e) => gui.log.push(e),
                                }
                                gui.reload(ctx);
                            })
                        });
                    }
                    if ui.button("Excluir definitivamente").clicked() {
                        let text = format!("Apagar de vez o backup \"{label}\"? Não será possível restaurar.");
                        self.confirm = Some((text, Pending::Purge(id.clone())));
                    }
                });
            }
        });
    }

    fn monitor_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Ok(root) = self.root.clone() else { return };
        ui.label("Monitore uma instalação para saber o que ela criou. A desinstalação fica mais precisa.");
        ui.label("Feche outros programas antes: o que eles criarem no período também aparece (desmarcado).");
        ui.add_space(8.0);

        ui.strong("Menu de contexto do Explorer");
        if let Ok(exe) = std::env::current_exe() {
            let state = shell::state(&exe);
            let (status, button, enable) = match state {
                shell::State::Off => ("Desativado.", "Ativar \"Instalação Monitorada\"", true),
                shell::State::On => ("Ativado para arquivos .exe e .msi.", "Desativar", false),
                shell::State::Stale => ("Aponta para outra cópia do LimpaTotal.", "Atualizar para esta cópia", true),
            };
            ui.label(status);
            if ui.button(button).clicked()
                && let Err(e) = shell::set_enabled(&exe, enable)
            {
                self.log.push(e);
            }
            ui.weak("No Windows 11 a opção fica em \"Mostrar mais opções\" (ou Shift+F10).");
        }
        ui.add_space(12.0);

        ui.strong("Instalador");
        let idle = self.monitor_job.is_none() && !monitor::running(&root);
        if ui.add_enabled(idle, egui::Button::new("Selecionar instalador e monitorar…")).clicked() {
            self.monitor_installer(&ctx, None);
        }
        if self.monitor_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Aguardando a instalação terminar…");
            });
        }
        if !monitor::running(&root) {
            return;
        }
        ui.add_space(12.0);
        ui.label("Monitoramento em andamento. Se ele não terminar sozinho, conclua depois de instalar.");
        let label = ui.label("Nome do programa (opcional):");
        ui.text_edit_singleline(&mut self.monitor_name).labelled_by(label.id);
        ui.horizontal(|ui| {
            if ui.button("Concluir agora").clicked() {
                let (root, name) = (root.clone(), self.monitor_name.clone());
                self.work(&ctx, "Comparando…", move || {
                    let result = monitor::finish(&root, &name);
                    Box::new(move |gui, ctx| match result {
                        Ok((name, created)) => {
                            // Para de esperar o instalador, que pode ter deixado o app aberto.
                            gui.monitor_job = None;
                            gui.log.push(format!("{name}: {} itens criados foram registrados.", created.len()));
                            gui.reload(ctx);
                        }
                        Err(e) => gui.log.push(e),
                    })
                });
            }
            if ui.button("Descartar").clicked() {
                let text = "Descartar o monitoramento em andamento? O que foi registrado será perdido.";
                self.confirm = Some((text.into(), Pending::DiscardMonitor));
            }
        });
    }
}

impl eframe::App for Gui {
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

        egui::Panel::top("topo").show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.selectable_label(self.tab.is_category(), "App").clicked() {
                    self.switch_tab(self.category);
                }
                for (tab, name) in [(Tab::Leftovers, "Resíduos"), (Tab::Backups, "Backups"), (Tab::Monitor, "Monitor")] {
                    if ui.selectable_label(self.tab == tab, name).clicked() {
                        self.switch_tab(tab);
                    }
                }
                if let Some((label, _)) = &self.busy {
                    ui.spinner();
                    ui.label(label);
                }
            });
            if self.tab.is_category() {
                ui.horizontal(|ui| {
                    ui.weak("App ›");
                    for (tab, name) in [
                        (Tab::Apps, "Normais"),
                        (Tab::Store, "Microsoft Store"),
                        (Tab::Features, "Recursos do Windows"),
                    ] {
                        if ui.selectable_label(self.tab == tab, name).clicked() {
                            self.switch_tab(tab);
                        }
                    }
                });
            }
            if !sys::is_admin() {
                ui.colored_label(ui.visuals().warn_fg_color, "Sem privilégios de administrador: várias operações vão falhar.");
            }
            if let Err(e) = &self.root {
                ui.colored_label(ui.visuals().error_fg_color, format!("Sem pasta de dados: {e}"));
            }
        });

        egui::Panel::bottom("registro").resizable(true).show(ui, |ui| {
            ui.strong("Registro");
            egui::ScrollArea::vertical().max_height(120.0).auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                for line in &self.log {
                    ui.label(line);
                }
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_enabled_ui(idle && self.confirm.is_none(), |ui| match self.tab {
                Tab::Apps | Tab::Store => self.apps_tab(ui),
                Tab::Features => self.features_tab(ui),
                Tab::Leftovers => self.leftovers_tab(ui),
                Tab::Backups => self.backups_tab(ui),
                Tab::Monitor => self.monitor_tab(ui),
            });
        });

        if let Some((text, pending)) = self.confirm.clone() {
            let modal = egui::Modal::new(egui::Id::unique("confirmar")).show(&ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(&text);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let yes = ui.button("Sim (Enter)");
                    let no = ui.button("Não (Esc)");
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
