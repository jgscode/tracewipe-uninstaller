//! Janela do LimpaTotal. Tudo que demora roda em outra thread e devolve uma atualização de estado.
use eframe::egui;
use limpatotal::blockers::{self, Action, Blocker};
use limpatotal::inventory::{self, App, Source};
use limpatotal::remove::{self, Backup};
use limpatotal::scan::{self, Confidence, Residue};
use limpatotal::{monitor, sys, uninstall};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

type Update = Box<dyn FnOnce(&mut Gui, &egui::Context) + Send>;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Apps,
    Leftovers,
    Backups,
    Monitor,
}

#[derive(Clone)]
enum Pending {
    Uninstall(App),
    Forced(App),
    Remove,
    Kill(Action),
    Reboot(String),
    Purge(String),
}

pub struct Gui {
    root: Result<PathBuf, String>,
    tab: Tab,
    apps: Vec<App>,
    filter: String,
    selected: Option<String>,
    blockers: Vec<Blocker>,
    /// Programa varrido e seus resíduos, com a marcação de cada um.
    leftovers: Option<(App, Vec<(Residue, bool)>)>,
    backup: Backup,
    backups: Vec<(String, String, usize)>,
    installer: String,
    monitor_name: String,
    confirm: Option<(String, Pending)>,
    log: Vec<String>,
    busy: Option<(String, Receiver<Update>)>,
    resume: Option<String>,
}

impl Gui {
    pub fn new(ctx: &egui::Context, resume: bool) -> Self {
        let mut gui = Gui {
            root: sys::data_dir(),
            tab: Tab::Apps,
            apps: Vec::new(),
            filter: String::new(),
            selected: None,
            blockers: Vec::new(),
            leftovers: None,
            backup: Backup::Quarantine,
            backups: Vec::new(),
            installer: String::new(),
            monitor_name: String::new(),
            confirm: None,
            log: Vec::new(),
            busy: None,
            resume: resume.then(sys::take_pending).flatten(),
        };
        gui.reload(ctx);
        gui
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
            Box::new(move |gui, _| {
                gui.apps = apps;
                gui.log.extend(warning);
                if let Some(id) = gui.resume.take() {
                    if gui.apps.iter().any(|a| a.id == id) {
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

    fn show_leftovers(&mut self, app: App, items: Vec<Residue>) {
        let items = items.into_iter().map(|r| (r.clone(), r.preselected())).collect();
        self.leftovers = Some((app, items));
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
                    gui.show_leftovers(app, items);
                    if run_uninstaller {
                        gui.reload(ctx);
                    }
                }
            })
        });
    }

    fn remove_selected(&mut self, ctx: &egui::Context) {
        let (Some((app, items)), Ok(root)) = (&self.leftovers, &self.root) else { return };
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
            Pending::Reboot(id) => {
                if let Err(e) = sys::reboot_and_resume(&id) {
                    self.log.push(e);
                } else {
                    self.log.push("Reiniciando em 30 s. Para cancelar: shutdown /a".into());
                }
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

    fn apps_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let label = ui.label("Buscar:");
            ui.text_edit_singleline(&mut self.filter).labelled_by(label.id);
            if ui.button("Atualizar").clicked() {
                self.reload(&ctx);
            }
        });

        if let Some(app) = self.selected_app() {
            ui.group(|ui| {
                ui.strong(&app.name);
                ui.label(format!("{} · {} · {:?}", app.publisher, app.version, app.source));
                if let Some(loc) = &app.location {
                    ui.label(loc.display().to_string());
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Desinstalar").clicked() {
                        let mut text = format!("Executar o desinstalador de \"{}\"? Isso não pode ser desfeito.", app.name);
                        if app.source == Source::Store {
                            text.push_str(" Os dados locais deste app da Store serão apagados e a quarentena não os recupera.");
                        }
                        self.confirm = Some((text, Pending::Uninstall(app.clone())));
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
                                self.resolve(&ctx, blocker.action.clone(), false);
                            }
                            if ui.button("Encerrar à força").clicked() {
                                let text = "Encerrar o processo sem salvar? Trabalho não salvo será perdido.";
                                self.confirm = Some((text.into(), Pending::Kill(blocker.action.clone())));
                            }
                        }
                        Action::Startup(_) => {
                            if ui.button("Desativar (pode ser desfeito em Backups)").clicked() {
                                self.resolve(&ctx, blocker.action.clone(), false);
                            }
                        }
                        Action::None => {}
                    });
                }
            });
        }

        let filter = self.filter.to_lowercase();
        let shown: Vec<(String, String)> = self
            .apps
            .iter()
            .filter(|a| a.name.to_lowercase().contains(&filter) || a.publisher.to_lowercase().contains(&filter))
            .map(|a| {
                let version = if a.version.is_empty() { String::new() } else { format!("  —  {}", a.version) };
                (a.id.clone(), format!("{}{version}", a.name))
            })
            .collect();
        ui.label(format!("{} programas", shown.len()));
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, height, shown.len(), |ui, rows| {
            for (id, text) in &shown[rows] {
                if ui.selectable_label(self.selected.as_ref() == Some(id), text).clicked() {
                    self.selected = Some(id.clone());
                    self.blockers.clear();
                }
            }
        });
    }

    fn leftovers_tab(&mut self, ui: &mut egui::Ui) {
        let Some((app, items)) = &mut self.leftovers else {
            ui.label("Nenhuma varredura. Escolha um programa em \"Programas\".");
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
        ui.label("Opcional: monitore uma instalação para saber o que ela criou. A desinstalação fica mais precisa.");
        ui.label("Feche outros programas antes: o que eles criarem no período também aparece (desmarcado).");
        ui.add_space(8.0);
        if !monitor::running(&root) {
            let label = ui.label("Instalador (opcional, caminho completo):");
            ui.text_edit_singleline(&mut self.installer).labelled_by(label.id);
            if ui.button("Iniciar monitoramento").clicked() {
                let installer = self.installer.trim().trim_matches('"').to_string();
                self.work(&ctx, "Fotografando o sistema…", move || {
                    let result = monitor::start(&root).and_then(|()| match installer.as_str() {
                        "" => Ok(()),
                        path if path.to_lowercase().ends_with(".msi") => {
                            let mut c = sys::system_exe("msiexec.exe");
                            c.arg("/i").arg(path);
                            c.spawn().map(drop).map_err(|e| e.to_string())
                        }
                        path => std::process::Command::new(path).spawn().map(drop).map_err(|e| e.to_string()),
                    });
                    Box::new(move |gui, _| {
                        gui.log.push(match result {
                            Ok(()) => "Monitorando. Instale o programa e depois clique em Concluir.".into(),
                            Err(e) => format!("Falha: {e}"),
                        })
                    })
                });
            }
        } else {
            let label = ui.label("Nome do programa instalado:");
            ui.text_edit_singleline(&mut self.monitor_name).labelled_by(label.id);
            let named = !self.monitor_name.trim().is_empty();
            if ui.add_enabled(named, egui::Button::new("Concluir monitoramento")).clicked() {
                let name = self.monitor_name.trim().to_string();
                self.work(&ctx, "Comparando…", move || {
                    let result = monitor::finish(&root, &name);
                    Box::new(move |gui, ctx| match result {
                        Ok(created) => {
                            gui.log.push(format!("{name}: {} itens criados foram registrados.", created.len()));
                            gui.reload(ctx);
                        }
                        Err(e) => gui.log.push(e),
                    })
                });
            }
        }
    }
}

impl eframe::App for Gui {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some((_, rx)) = &self.busy
            && let Ok(update) = rx.try_recv()
        {
            self.busy = None;
            update(self, &ctx);
        }
        let idle = self.busy.is_none();

        egui::Panel::top("topo").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (tab, name) in [(Tab::Apps, "Programas"), (Tab::Leftovers, "Resíduos"), (Tab::Backups, "Backups"), (Tab::Monitor, "Monitor")] {
                    if ui.selectable_label(self.tab == tab, name).clicked() {
                        self.tab = tab;
                        if let (Tab::Backups, Ok(root)) = (tab, &self.root) {
                            self.backups = remove::list_backups(root);
                        }
                    }
                }
                if let Some((label, _)) = &self.busy {
                    ui.spinner();
                    ui.label(label);
                }
            });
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
                Tab::Apps => self.apps_tab(ui),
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
                ui.horizontal(|ui| (ui.button("Cancelar").clicked(), ui.button("Confirmar").clicked())).inner
            });
            let (cancel, ok) = modal.inner;
            if ok {
                self.confirm = None;
                self.execute(&ctx, pending);
            } else if cancel || modal.should_close() {
                self.confirm = None;
            }
        }
    }
}
