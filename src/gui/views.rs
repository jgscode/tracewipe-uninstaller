//! As telas. Só desenham e disparam as ações definidas em `gui.rs`.
use super::columns::{self, Col, HeaderAction};
use super::filters::{LastUse, day};
use super::preferences::BACKUPS;
use super::theme::{self, badge, card, danger, empty_state, primary, title};
use super::{Gui, Leftovers, Pending, RowAction, SortBy, Tab, endangered, mark_all, mark_recommended, marked_kb, size_text, sort_apps, web_url};
use eframe::egui::{self, RichText, vec2};
use egui_extras::{Column, TableBuilder};
use tracewipe::blockers::Action;
use tracewipe::features::{Feature, State};
use tracewipe::inventory::{App, Field, Source};
use tracewipe::remove::{self, Backup, Target};
use tracewipe::scan::{Residue, Risk};
use tracewipe::{monitor, shell, sys};
use std::path::PathBuf;
use std::time::SystemTime;
use std::collections::HashMap;

const ROW: f32 = 34.0;

/// Campo de busca com ícone; Ctrl+F leva o cursor até ele.
fn search_box(ui: &mut egui::Ui, text: &mut String, hint: &str) {
    let by = ui.label(theme::icon(theme::SEARCH, 15.0).weak());
    let width = (ui.available_width() - 500.0).clamp(140.0, 420.0);
    let field = ui
        .add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(vec2(10.0, 6.0)))
        .labelled_by(by.id)
        .on_hover_text("Ctrl+F");
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
        field.request_focus();
    }
    if !text.is_empty() && ui.button("Limpar").clicked() {
        text.clear();
    }
}

fn loading(ui: &mut egui::Ui, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(48.0);
        ui.spinner();
        ui.label(text);
    });
}

/// Menu de botão direito. Os itens destrutivos pedem a mesma confirmação dos botões.
fn row_menu(ui: &mut egui::Ui, app: &App, chosen: &mut Option<(RowAction, App)>) {
    let mut item = |ui: &mut egui::Ui, text: &str, action| {
        if ui.button(text).clicked() {
            *chosen = Some((action, app.clone()));
        }
    };
    ui.label(title(&app.name));
    if app.protected {
        let why = if app.is_this_app() { "Este é o próprio TraceWipe" } else { "Protegido pelo Windows" };
        ui.label(RichText::new(why).small().weak());
    }
    ui.separator();
    item(ui, "Ver detalhes", RowAction::Details);
    if !app.protected {
        item(ui, "Desinstalar…", RowAction::Uninstall);
        item(ui, "Ver resíduos (sem remover)", RowAction::Preview);
        item(ui, "O que está bloqueando?", RowAction::Blockers);
        if app.source != Source::Store {
            item(ui, "Remoção forçada…", RowAction::Forced);
        }
    }
    ui.separator();
    // A pasta de um app da Store é restrita pelo Windows.
    if app.source != Source::Store && app.location.as_ref().is_some_and(|d| d.is_dir()) {
        item(ui, "Abrir a pasta", RowAction::OpenFolder);
    }
    if web_url(&app.website) {
        item(ui, "Abrir o site", RowAction::OpenSite);
    }
    item(ui, "Copiar o nome", RowAction::CopyName);
}

fn type_name(source: &Source) -> &'static str {
    match source {
        Source::Win32 => "Programa clássico",
        Source::Msi => "Instalador MSI",
        Source::Store => "Microsoft Store",
    }
}

/// Lugar do ícone que falta: a inicial do nome.
fn placeholder(ui: &mut egui::Ui, name: &str, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let p = theme::palette(ui.visuals().dark_mode);
    ui.painter().rect_filled(rect, 5.0, p.accent.gamma_multiply(0.35));
    let initial = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let font = egui::FontId::proportional(size * 0.58);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, initial, font, ui.visuals().strong_text_color());
}

impl Gui {
    pub(super) fn apps_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            search_box(ui, &mut self.filter, "Procurar um programa");
            self.filters.menu(ui, self.usage.as_ref().and_then(|u| u.since), &self.drives);
            let by = ui.label(RichText::new("Buscar por").weak());
            egui::ComboBox::from_id_salt("campo")
                .selected_text(self.field.label())
                .show_ui(ui, |ui| {
                    for field in Field::ALL {
                        ui.selectable_value(&mut self.field, field, field.label());
                    }
                })
                .response
                .labelled_by(by.id);
            if ui.button("Atualizar").clicked() {
                self.reload(&ctx);
            }
        });

        if let Some(app) = self.selected_app() {
            let side = theme::page(ui, egui::Margin { left: theme::EDGE, ..Default::default() });
            let panel = egui::Panel::right("detalhes").resizable(true).default_size(340.0).size_range(290.0..=470.0);
            panel.frame(side).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.details(ui, &app));
            });
        }
        self.table(ui);
    }

    fn details(&mut self, ui: &mut egui::Ui, app: &App) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            match self.icons.get(&app.id) {
                Some(icon) => {
                    ui.add(egui::Image::new(icon).fit_to_exact_size(vec2(44.0, 44.0)));
                }
                None => placeholder(ui, &app.name, 44.0),
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if ui.button("Fechar detalhes").clicked() {
                    self.selected = None;
                    self.blockers.clear();
                }
            });
        });
        ui.add(egui::Label::new(RichText::new(&app.name).heading()).wrap());
        if !app.publisher.is_empty() {
            ui.label(RichText::new(&app.publisher).weak());
        }
        ui.add_space(4.0);

        if app.is_this_app() {
            card(ui, |ui| {
                ui.label("Este é o próprio TraceWipe. Para desinstalá-lo, use as Configurações do Windows.");
            });
        } else if app.protected {
            card(ui, |ui| {
                badge(ui, "Protegido pelo Windows", theme::palette(ui.visuals().dark_mode).warn);
                ui.label("Faz parte do Windows e está marcado como não removível. Removê-lo à força pode quebrar outras funções.");
            });
        } else {
            let width = ui.available_width();
            if danger(ui, "Desinstalar", width).clicked() {
                self.confirm_uninstall(app.clone());
            }
            if ui
                .add_sized(vec2(width, 32.0), egui::Button::new("Ver resíduos (sem remover)"))
                .on_hover_text("Mostra o que sobraria. Nada é apagado.")
                .clicked()
            {
                self.preview(&ctx, app.clone());
            }
            ui.add_space(6.0);

            // Botão comum em vez de cabeçalho recolhível: assim leitores de tela conseguem acioná-lo.
            let open = self.show_trouble;
            let mark = if open { "▾" } else { "▸" };
            let toggle = egui::Button::new(title(format!("{mark} Problemas para desinstalar?"))).frame_when_inactive(false);
            if ui.add(toggle).clicked() {
                self.show_trouble = !open;
            }
            if open {
                if ui.button("O que está bloqueando?").clicked() {
                    self.check_blockers(&ctx, app.clone());
                }
                if ui.button("Reiniciar e tentar de novo").clicked() {
                    let text = "Reiniciar o computador em 30 s e reabrir o TraceWipe no próximo logon? Salve seu trabalho antes.";
                    self.confirm = Some((text.into(), Pending::Reboot(app.id.clone())));
                }
                if app.source != Source::Store
                    && ui.button("Remoção forçada").on_hover_text("Para desinstaladores quebrados").clicked()
                {
                    self.confirm_forced(app.clone());
                }
                for blocker in self.blockers.clone() {
                    card(ui, |ui| {
                        ui.add(egui::Label::new(&blocker.description).wrap());
                        ui.add(egui::Label::new(RichText::new(&blocker.suggestion).weak()).wrap());
                        ui.horizontal_wrapped(|ui| match &blocker.action {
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
                    });
                }
            }
            ui.add_space(6.0);
        }
        ui.add_space(6.0);

        let estimated = if app.date_estimated && !app.install_date.is_empty() { " (estimada)" } else { "" };
        let location = app.location.as_ref().map(|l| l.display().to_string()).unwrap_or_default();
        let last_use = match &self.usage {
            None => "calculando…".to_string(),
            Some(_) => self.last_used(app).map_or("sem registro".into(), day),
        };
        card(ui, |ui| {
            for (label, value) in [
                ("Versão", app.version.clone()),
                ("Tamanho", self.size_of(app)),
                ("Plataforma", app.platform.clone()),
                ("Instalado em", format!("{}{estimated}", app.date_br())),
                ("Último uso", last_use),
                ("Tipo", type_name(&app.source).to_string()),
                ("Pasta", location),
                ("Comentário", app.comment.clone()),
            ] {
                if value.trim().is_empty() {
                    continue;
                }
                // Rótulo colado ao próprio valor; a folga separa um par do outro.
                ui.label(RichText::new(label).small().weak());
                ui.add_space(-6.0);
                ui.add(egui::Label::new(value).wrap());
                ui.add_space(2.0);
            }
            if !app.website.is_empty() {
                ui.label(RichText::new("Site").small().weak());
                if !web_url(&app.website) {
                    ui.add(egui::Label::new(&app.website).wrap());
                } else if ui.link(&app.website).clicked() {
                    self.open_in_explorer(&app.website);
                }
            }
        });
    }

    fn last_used(&self, app: &App) -> Option<SystemTime> {
        self.usage.as_ref()?.last.get(&app.id).copied()
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        let store = self.tab == Tab::Store;
        // Filtro de uso sem os registros ainda lidos mostraria uma lista vazia enganosa.
        if self.filters.last_use != LastUse::Any && self.usage.is_none() && !self.apps.is_empty() {
            loading(ui, "Lendo os registros de uso…");
            return;
        }
        let now = SystemTime::now();
        let mut shown: Vec<&App> = self
            .apps
            .iter()
            .filter(|a| (a.source == Source::Store) == store && a.matches(self.field, &self.filter))
            .filter(|a| {
                let drive = a.location.as_deref().and_then(sys::drive_letter);
                self.filters.matches(self.last_used(a), drive, now)
            })
            .collect();
        if shown.is_empty() {
            if self.apps.is_empty() && self.busy.is_some() {
                loading(ui, "Listando os programas instalados…");
            } else if self.filters.active() > 0 {
                let note = "O filtro só mostra o que os registros do Windows permitem afirmar.";
                empty_state(ui, theme::SEARCH, "Nenhum programa com esse filtro", note);
                ui.vertical_centered(|ui| {
                    if ui.button("Limpar filtros").clicked() {
                        self.filters = Default::default();
                    }
                });
            } else if self.filter.trim().is_empty() {
                empty_state(ui, theme::PACKAGE, "Nenhum programa aqui", "Use \"Atualizar\" para listar de novo.");
            } else {
                empty_state(ui, theme::SEARCH, "Nada encontrado", "Tente outro texto ou mude o campo em \"Buscar por\".");
            }
            return;
        }
        let (by, descending) = self.sort;
        sort_apps(&mut shown, by, descending, |a| self.size_kb(a));
        let noun = match (store, shown.len()) {
            (true, 1) => "app da Store",
            (true, _) => "apps da Store",
            (false, 1) => "programa",
            (false, _) => "programas",
        };
        let count = format!("{} {noun}", shown.len());
        // As etiquetas mudam `self.filters`, que não empresta nada da lista.
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(count).weak());
            self.filters.chips(ui);
        });
        let with_use = self.filters.last_use != LastUse::Any;

        // Com o painel aberto, o que ele já mostra sai da tabela.
        let compact = self.selected_app().is_some();
        let mut order = columns::order(&self.settings.columns);
        let visible: Vec<Col> = order
            .iter()
            .copied()
            .filter(|col| match col {
                Col::LastUse => with_use,
                Col::Location | Col::Platform | Col::Site | Col::Comment => !compact,
                _ => true,
            })
            .collect();

        let mut clicked = None;
        let mut header_action = None;
        let mut chosen = None;
        let mut widths = Vec::new();
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            let height = ui.available_height();
            // Rótulos não selecionáveis, para o clique chegar à linha.
            ui.style_mut().interaction.selectable_labels = false;
            ui.spacing_mut().item_spacing.x = f32::from(theme::EDGE);
            let mut table = TableBuilder::new(ui)
                // A largura é guardada por posição: cada conjunto de colunas tem a sua.
                .id_salt(&visible)
                .striped(true)
                .resizable(true)
                .sense(egui::Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .max_scroll_height(height)
                .column(Column::exact(30.0));
            for (index, col) in visible.iter().enumerate() {
                let column = if index + 1 == visible.len() {
                    Column::remainder()
                } else {
                    Column::initial(self.widths.get(col).copied().unwrap_or(col.width()))
                };
                table = table.column(column.at_least(60.0).clip(true));
            }
            table
                .header(30.0, |mut row| {
                    row.col(|_| {});
                    for (index, &col) in visible.iter().enumerate() {
                        row.col(|ui| {
                            // Acompanha a coluna quando ela muda de lugar. A última só preenche a sobra.
                            if index + 1 < visible.len() {
                                widths.push((col, ui.max_rect().width()));
                            }
                            let sort = col.sort().filter(|key| *key == by).map(|_| descending);
                            if let Some(action) = columns::header(ui, col, sort) {
                                header_action = Some(action);
                            }
                        });
                    }
                })
                .body(|body| {
                    body.rows(ROW, shown.len(), |mut row| {
                        let app = shown[row.index()];
                        let selected = self.selected.as_ref() == Some(&app.id);
                        row.set_selected(selected);
                        row.col(|ui| match self.icons.get(&app.id) {
                            Some(icon) => {
                                ui.add(egui::Image::new(icon).fit_to_exact_size(vec2(22.0, 22.0)));
                            }
                            None => placeholder(ui, &app.name, 22.0),
                        });
                        // O nome é um item selecionável: acessível por teclado e leitor de tela.
                        row.col(|ui| {
                            let name = egui::Button::selectable(selected, &app.name).frame_when_inactive(false);
                            let name = ui.add(name);
                            if name.clicked() {
                                clicked = Some(app.id.clone());
                            }
                            name.context_menu(|ui| row_menu(ui, app, &mut chosen));
                        });
                        for &column in visible.iter().skip(1) {
                            let mut date = app.date_br();
                            if app.date_estimated && !date.is_empty() {
                                date.insert(0, '~');
                            }
                            let size = self.size_of(app);
                            let (text, approximate) = match column {
                                Col::LastUse => (self.last_used(app).map_or("sem registro".into(), day), None),
                                Col::Version => (app.version.clone(), None),
                                Col::Publisher => (app.publisher.clone(), None),
                                Col::Size => (size, Some("~ medido na pasta, não declarado pelo programa")),
                                Col::Location => {
                                    (app.location.as_ref().map(|l| l.display().to_string()).unwrap_or_default(), None)
                                }
                                Col::Date => (date, Some("~ data estimada")),
                                Col::Platform => (app.platform.clone(), Some("~ deduzida do registro")),
                                Col::Site => (app.website.clone(), None),
                                Col::Comment => (app.comment.clone(), None),
                                // Sempre a primeira, desenhada acima.
                                Col::Name => continue,
                            };
                            row.col(|ui| {
                                let tip = approximate.filter(|_| text.starts_with('~'));
                                let label = ui.label(text);
                                if let Some(tip) = tip {
                                    label.on_hover_text(tip);
                                }
                            });
                        }
                        let whole = row.response();
                        if whole.clicked() {
                            clicked = Some(app.id.clone());
                        }
                        whole.context_menu(|ui| row_menu(ui, app, &mut chosen));
                    });
                });
        });
        self.widths.extend(widths);
        match header_action {
            Some(HeaderAction::Sort(key)) => {
                // Tamanho e data começam pelo maior e pelo mais recente.
                let start_descending = matches!(key, SortBy::Size | SortBy::Date);
                self.sort = (key, if by == key { !descending } else { start_descending });
            }
            Some(HeaderAction::Move { dragged, target, after }) => {
                let before = order.clone();
                columns::move_column(&mut order, dragged, target, after);
                if order != before {
                    self.settings.columns = order.iter().map(|col| col.key().to_string()).collect();
                    self.store_settings();
                }
            }
            None => {}
        }
        if let Some(id) = clicked {
            self.select(id);
        }
        if let Some((action, app)) = chosen {
            self.run_row_action(ui.ctx(), action, app);
        }
    }

    pub(super) fn features_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            search_box(ui, &mut self.filter, "Procurar um recurso");
            if ui.button("Atualizar").clicked() {
                self.load_features(&ctx);
            }
        });
        let Some(list) = &self.features else {
            loading(ui, "Consultando os recursos do Windows…");
            return;
        };
        let query = self.filter.trim().to_lowercase();
        let shown: Vec<&Feature> = list
            .iter()
            .filter(|f| f.caption.to_lowercase().contains(&query) || f.name.to_lowercase().contains(&query))
            .collect();
        if shown.is_empty() {
            empty_state(ui, theme::SEARCH, "Nenhum recurso", "Tente outro texto ou use \"Atualizar\".");
            return;
        }
        let enabled = shown.iter().filter(|f| f.state == State::Enabled).count();
        ui.label(RichText::new(format!("{} recursos · {enabled} ativados", shown.len())).weak());
        let mut asked = None;
        let good = theme::palette(ui.visuals().dark_mode).good;
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            let height = ui.available_height();
            ui.spacing_mut().item_spacing.x = f32::from(theme::EDGE);
            TableBuilder::new(ui)
                .striped(true)
                .resizable(true)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .max_scroll_height(height)
                .column(Column::initial(390.0).at_least(120.0).clip(true))
                .column(Column::initial(110.0))
                .column(Column::initial(100.0))
                .column(Column::remainder().at_least(100.0).clip(true))
                .header(30.0, |mut header| {
                    for text in ["Recurso", "Estado", "Ação", "Identificador"] {
                        header.col(|ui| {
                            ui.label(title(text).weak());
                        });
                    }
                })
                .body(|body| {
                    body.rows(ROW + 2.0, shown.len(), |mut row| {
                        let feature = shown[row.index()];
                        row.col(|ui| {
                            ui.label(&feature.caption);
                        });
                        row.col(|ui| {
                            let color = if feature.state == State::Enabled { good } else { ui.visuals().weak_text_color() };
                            ui.label(RichText::new(feature.state.label()).color(color));
                        });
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
                        row.col(|ui| {
                            ui.label(RichText::new(&feature.name).weak());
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

    pub(super) fn leftovers_tab(&mut self, ui: &mut egui::Ui) {
        let Some(Leftovers { app, items, preview, sizes, .. }) = &mut self.leftovers else {
            empty_state(ui, theme::CLEAN, "Nenhuma varredura ainda", "Escolha um programa e desinstale ou veja os resíduos.");
            ui.vertical_centered(|ui| {
                if primary(ui, "Ir para os programas", 200.0).clicked() {
                    self.switch_tab(self.category);
                }
            });
            return;
        };
        let preview = *preview;
        let p = theme::palette(ui.visuals().dark_mode);
        if preview {
            let mut uninstall = None;
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    badge(ui, "SOMENTE LEITURA", p.warn);
                    ui.label(RichText::new(format!("Prévia de {}", app.name)).heading());
                });
                ui.label("O programa continua instalado; nada pode ser removido por esta tela.");
                if danger(ui, "Desinstalar agora", 180.0).clicked() {
                    uninstall = Some(app.clone());
                }
            });
            if let Some(dir) = residue_list(ui, items, sizes, false) {
                self.open_in_explorer(dir);
            }
            if let Some(app) = uninstall {
                self.confirm_uninstall(app);
            }
            return;
        }

        ui.label(RichText::new(format!("Resíduos de {}", app.name)).heading());
        ui.label(RichText::new("Só os itens marcados serão removidos. Risco médio e alto vêm desmarcados.").weak());

        // A barra de ação fica sempre à vista, abaixo da lista.
        let count = items.iter().filter(|i| i.1).count();
        let personal = items.iter().filter(|i| i.1 && i.0.user_data).count();
        let bar = theme::page(ui, egui::Margin { top: theme::BLOCK, ..Default::default() });
        egui::Panel::bottom("acoes").frame(bar).show(ui, |ui| {
            let (kb, missing) = marked_kb(items, sizes);
            let size = format!("{}{}", size_text(kb), if missing { " (ainda medindo…)" } else { "" });
            // Num quadro próprio: é a escolha que decide se dá para voltar atrás.
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(title("Backup (opcional):"));
                    for (mode, name) in BACKUPS {
                        ui.selectable_value(&mut self.backup, mode, name);
                    }
                });
                let (color, effect) = match self.backup {
                    Backup::None => (p.bad, format!("Apaga de vez e libera cerca de {size}. Não há como recuperar.")),
                    Backup::RestorePoint => (
                        p.warn,
                        format!("Libera cerca de {size}. O ponto de restauração não recupera documentos nem AppData."),
                    ),
                    Backup::Quarantine | Backup::Both => (
                        p.good,
                        format!("Dá para restaurar. {size} só são liberados quando o backup for excluído."),
                    ),
                };
                ui.colored_label(color, effect);
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("Marcar todos").on_hover_text("Os itens de \"Preservar\" são marcados um a um.").clicked() {
                    mark_all(items);
                }
                if ui.button("Marcar recomendados").clicked() {
                    mark_recommended(items);
                }
                if ui.button("Desmarcar todos").clicked() {
                    items.iter_mut().for_each(|i| i.1 = false);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let text = match self.backup {
                        Backup::None => format!("Apagar de vez ({count})"),
                        _ => format!("Remover {count} itens"),
                    };
                    if ui.add_enabled_ui(count > 0, |ui| danger(ui, &text, 180.0)).inner.clicked() {
                        let mut text = format!("Remover {count} itens de \"{}\"?", app.name);
                        let kept = endangered(items);
                        if !kept.is_empty() {
                            text.push_str(&format!("\n\nATENÇÃO, itens a preservar:\n{}\n\n", kept.join("\n")));
                        }
                        if personal > 0 {
                            text.push_str(&format!(" {personal} deles podem conter dados pessoais."));
                        }
                        match self.backup {
                            Backup::RestorePoint => {
                                text.push_str(" Os arquivos NÃO poderão ser recuperados pela quarentena.")
                            }
                            Backup::None => text.push_str(" Sem backup: a remoção é definitiva e não pode ser desfeita."),
                            Backup::Quarantine | Backup::Both => {}
                        }
                        self.confirm = Some((text, Pending::Remove));
                    }
                });
            });
        });
        let open = residue_list(ui, items, sizes, true);
        if let Some(dir) = open {
            self.open_in_explorer(dir);
        }
    }

    pub(super) fn backups_tab(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.label(RichText::new("Backups").heading());
        ui.label(RichText::new("Sessões de quarentena. Restaurar não sobrescreve o que já existe.").weak());
        if self.backups.is_empty() {
            empty_state(ui, theme::HISTORY, "Nenhum backup", "O que for removido com quarentena aparece aqui.");
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (root, id, label, count) in self.backups.clone() {
                card(ui, |ui| {
                    ui.add(egui::Label::new(title(&label)).wrap());
                    let noun = if count == 1 { "item" } else { "itens" };
                    ui.label(RichText::new(format!("{count} {noun}")).weak());
                    ui.horizontal(|ui| {
                        if primary(ui, "Restaurar", 110.0).clicked() {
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
                            self.confirm = Some((text, Pending::Purge(root.clone(), id.clone())));
                        }
                    });
                });
            }
        });
    }

    pub(super) fn monitor_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.monitor_cards(ui));
    }

    fn monitor_cards(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let Ok(root) = self.root.clone() else { return };
        ui.label(RichText::new("Instalação monitorada").heading());
        ui.label("Monitore uma instalação para saber o que ela criou. A desinstalação fica mais precisa.");
        ui.label(RichText::new("Feche outros programas antes: o que eles criarem no período também aparece (desmarcado).").weak());

        let running = monitor::running(&root);
        if running {
            let p = theme::palette(ui.visuals().dark_mode);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    badge(ui, "EM ANDAMENTO", p.warn);
                    if self.monitor_job.is_some() {
                        ui.spinner();
                        ui.label("Aguardando a instalação terminar…");
                    }
                });
                ui.label("Se o monitoramento não terminar sozinho, conclua depois de instalar.");
                let label = ui.label("Nome do programa (opcional):");
                ui.text_edit_singleline(&mut self.monitor_name).labelled_by(label.id);
                ui.horizontal(|ui| {
                    if primary(ui, "Concluir agora", 130.0).clicked() {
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
            });
        }

        card(ui, |ui| {
            ui.label(title("Escolher um instalador"));
            ui.label(RichText::new("O TraceWipe executa o arquivo e registra o que for criado.").weak());
            let idle = self.monitor_job.is_none() && !running;
            let button = ui.add_enabled_ui(idle, |ui| primary(ui, "Selecionar instalador e monitorar…", 280.0));
            if button.inner.clicked() {
                self.monitor_installer(&ctx, None);
            }
            // O seletor de arquivo ainda está aberto.
            if self.monitor_job.is_some() && !running {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Aguardando o instalador…");
                });
            }
        });

        card(ui, |ui| {
            ui.label(title("Pelo menu de contexto do Explorer"));
            ui.label(RichText::new("Botão direito num .exe ou .msi e \"Instalação Monitorada\".").weak());
            let Ok(exe) = std::env::current_exe() else { return };
            let p = theme::palette(ui.visuals().dark_mode);
            let (status, color, button, enable) = match shell::state(&exe) {
                shell::State::Off => ("Desativado", ui.visuals().weak_text_color(), "Ativar \"Instalação Monitorada\"", true),
                shell::State::On => ("Ativado para .exe e .msi", p.good, "Desativar", false),
                shell::State::Stale => ("Aponta para outra cópia do TraceWipe", p.warn, "Atualizar para esta cópia", true),
            };
            badge(ui, status, color);
            if ui.button(button).clicked()
                && let Err(e) = shell::set_enabled(&exe, enable)
            {
                self.log.push(e);
            }
            ui.label(RichText::new("No Windows 11 a opção fica em \"Mostrar mais opções\" (ou Shift+F10).").small().weak());
        });
    }
}

/// Resíduos agrupados por tipo. Na prévia (`editable` falso) não há o que marcar.
/// Devolve a pasta que pediram para abrir.
fn residue_list(
    ui: &mut egui::Ui,
    items: &mut [(Residue, bool)],
    sizes: &HashMap<PathBuf, u64>,
    editable: bool,
) -> Option<PathBuf> {
    if items.is_empty() {
        empty_state(ui, theme::CLEAN, "Nenhum resíduo encontrado", "Não há nada para limpar.");
        return None;
    }
    let p = theme::palette(ui.visuals().dark_mode);
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        const GROUPS: [&str; 5] = ["Preservar", "Arquivos e pastas", "Registro e variáveis", "Serviços", "Tarefas agendadas"];
        for (group, heading) in GROUPS.iter().enumerate() {
            let of_group = |r: &Residue| {
                group == match r.target {
                    _ if r.risk() == Risk::High => 0,
                    Target::Path(_) => 1,
                    Target::Key(_) | Target::Value { .. } | Target::PathEntry { .. } => 2,
                    Target::Service(_) => 3,
                    Target::Task(_) => 4,
                }
            };
            let count = items.iter().filter(|i| of_group(&i.0)).count();
            if count == 0 {
                continue;
            }
            ui.add_space(4.0);
            ui.label(title(format!("{heading} ({count})")));
            if group == 0 {
                ui.label(RichText::new("Pode ser trabalho seu ou algo compartilhado. Abra e confira; \"Marcar todos\" não inclui estes.").color(p.bad));
            }
            card(ui, |ui| {
                for (index, (residue, marked)) in items.iter_mut().filter(|i| of_group(&i.0)).enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    ui.spacing_mut().interact_size.y = 30.0;
                    if editable {
                        ui.scope(|ui| {
                            theme::visible_boxes(ui);
                            ui.checkbox(marked, residue.target.to_string());
                        });
                    } else {
                        ui.add(egui::Label::new(residue.target.to_string()).wrap());
                    }
                    // A altura da linha vem daqui; sem isso as etiquetas parecem botões.
                    ui.spacing_mut().interact_size.y = 0.0;
                    ui.horizontal_wrapped(|ui| {
                        let (text, color) = match residue.risk() {
                            Risk::Low => ("risco baixo", p.good),
                            Risk::Medium => ("risco médio", p.warn),
                            Risk::High => ("risco alto", p.bad),
                        };
                        badge(ui, text, color);
                        if residue.user_data {
                            badge(ui, "pode ter dados pessoais", p.bad);
                        }
                        if let Target::Path(path) = &residue.target {
                            let text = sizes.get(path).map_or("medindo…".into(), |kb| size_text(*kb));
                            ui.label(RichText::new(text).small().strong());
                        }
                        ui.label(RichText::new(&residue.evidence).small().weak());
                    });
                    // Só pasta: o Explorer executaria um arquivo.
                    if group == 0
                        && let Target::Path(dir) = &residue.target
                        && dir.is_dir()
                        && ui.button("Abrir a pasta").clicked()
                    {
                        open = Some(dir.clone());
                    }
                }
            });
        }
    });
    open
}
