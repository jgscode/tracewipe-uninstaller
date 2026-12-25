//! Página de configurações. Cada mudança é gravada e vale na hora.
use super::theme::{self, card, title};
use super::{Gui, Tab, apply_theme, tray};
use eframe::egui::{self, RichText};
use tracewipe::remove::Backup;
use tracewipe::settings::{Settings, Theme};
use tracewipe::sys;

impl Gui {
    pub(super) fn open_settings(&mut self) {
        // O estado vem da tarefa agendada de verdade, não do arquivo.
        self.autostart = sys::starts_with_windows();
        self.switch_tab(Tab::Settings);
    }

    /// Cria ou retira o ícone conforme as preferências.
    pub(super) fn apply_tray(&mut self) {
        let wanted = self.settings.close_to_tray || self.settings.minimize_to_tray;
        if !wanted {
            self.tray = None;
        } else if self.tray.is_none() {
            match tray::create() {
                Ok(icon) => self.tray = Some(icon),
                Err(e) => self.log.push(format!("Falha: {e}")),
            }
        }
    }

    pub(super) fn store_settings(&mut self) {
        let Ok(root) = &self.root else { return };
        if let Err(e) = self.settings.save(root) {
            self.log.push(format!("Falha: {e}"));
        }
    }

    fn choose_quarantine(&mut self, ctx: &egui::Context) {
        let mut settings = self.settings.clone();
        self.work(ctx, "Escolhendo a pasta de quarentena…", move || {
            let chosen = rfd::FileDialog::new().set_title("Onde guardar a quarentena").pick_folder();
            let result = chosen.map(|dir| settings.set_quarantine(Some(&dir)).map(|()| settings));
            Box::new(move |gui, _| match result {
                Some(Ok(settings)) => {
                    gui.settings = settings;
                    gui.store_settings();
                }
                Some(Err(e)) => gui.log.push(format!("Falha: {e}")),
                None => {}
            })
        });
    }

    pub(super) fn settings_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.settings_cards(ui));
    }

    fn settings_cards(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let before = self.settings.clone();
        let Ok(data) = self.root.clone() else { return };
        theme::visible_boxes(ui);
        ui.label(RichText::new("Configurações").heading());

        card(ui, |ui| {
            ui.label(title("Caminho da quarentena"));
            match self.settings.quarantine_root(&data) {
                Ok(root) => {
                    ui.add(egui::Label::new(root.join("quarentena").display().to_string()).wrap());
                }
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            }
            ui.label(RichText::new("Vale para os próximos backups; os atuais ficam onde estão e continuam listados.").weak());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Alterar pasta…").clicked() {
                    self.choose_quarantine(&ctx);
                }
                if ui.button("Usar o local padrão").clicked() {
                    match self.settings.set_quarantine(None) {
                        Ok(()) => {}
                        Err(e) => self.log.push(e),
                    }
                }
            });
        });

        card(ui, |ui| {
            ui.label(title("Inicialização"));
            let mut autostart = self.autostart;
            if ui.checkbox(&mut autostart, "Iniciar com o Windows").changed() {
                // Cria a tarefa pelo PowerShell: fora da thread da janela.
                self.work(&ctx, "Configurando a inicialização…", move || {
                    let result = sys::set_start_with_windows(autostart);
                    let enabled = sys::starts_with_windows();
                    Box::new(move |gui, _| {
                        gui.autostart = enabled;
                        if let Err(e) = result {
                            gui.log.push(format!("Falha: {e}"));
                        }
                    })
                });
            }
            ui.checkbox(&mut self.settings.start_minimized, "Iniciar minimizado");
        });

        card(ui, |ui| {
            ui.label(title("Bandeja do sistema (tray)"));
            ui.checkbox(&mut self.settings.close_to_tray, "Fechar para a bandeja");
            ui.checkbox(&mut self.settings.minimize_to_tray, "Minimizar para a bandeja");
            ui.label(RichText::new("Clique no ícone para abrir; \"Sair\", no botão direito, encerra.").weak());
        });

        card(ui, |ui| {
            ui.label(title("Padrões"));
            ui.horizontal_wrapped(|ui| {
                ui.label("Backup ao remover:");
                for (mode, name) in BACKUPS {
                    ui.selectable_value(&mut self.settings.default_backup, mode, name);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Tema:");
                for (theme, name) in [(Theme::System, "Do sistema"), (Theme::Light, "Claro"), (Theme::Dark, "Escuro")] {
                    ui.selectable_value(&mut self.settings.theme, theme, name);
                }
            });
        });

        if self.settings != before {
            self.settings_changed(&ctx, &before);
        }
    }

    fn settings_changed(&mut self, ctx: &egui::Context, before: &Settings) {
        if self.settings.default_backup != before.default_backup {
            self.backup = self.settings.default_backup;
        }
        apply_theme(ctx, self.settings.theme);
        self.apply_tray();
        self.store_settings();
    }
}

pub(super) const BACKUPS: [(Backup, &str); 4] = [
    (Backup::None, "Sem backup"),
    (Backup::Quarantine, "Quarentena"),
    (Backup::RestorePoint, "Ponto de restauração"),
    (Backup::Both, "Os dois"),
];
