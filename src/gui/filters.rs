//! Filtros da lista de programas, todos num só menu. Um filtro novo é um campo em `Filters`, sua
//! regra em `matches`, sua etiqueta em `chips` e uma seção em `menu`.
use eframe::egui::{self, RichText};
use limpatotal::inventory::{br_date, date_of};
use std::time::{Duration, SystemTime};

/// "17/03/2026"
pub fn day(time: SystemTime) -> String {
    br_date(&date_of(time).unwrap_or_default())
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum LastUse {
    #[default]
    Any,
    /// Há registro, e ele é mais antigo que esta quantidade de dias.
    OlderThan(u64),
    Unknown,
}

impl LastUse {
    const ALL: [Self; 6] =
        [Self::Any, Self::OlderThan(30), Self::OlderThan(90), Self::OlderThan(182), Self::OlderThan(365), Self::Unknown];

    fn label(self) -> &'static str {
        match self {
            Self::Any => "Qualquer",
            Self::OlderThan(30) => "Há mais de 30 dias",
            Self::OlderThan(90) => "Há mais de 90 dias",
            Self::OlderThan(182) => "Há mais de 6 meses",
            Self::OlderThan(_) => "Há mais de 1 ano",
            Self::Unknown => "Sem registro de uso",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Filters {
    pub last_use: LastUse,
}

impl Filters {
    pub fn active(&self) -> usize {
        usize::from(self.last_use != LastUse::Any)
    }

    /// `used` é o último uso registrado. Quem não tem registro nunca conta como "há mais de".
    /// A data de instalação não entra: ela muda a cada atualização.
    pub fn matches(&self, used: Option<SystemTime>, now: SystemTime) -> bool {
        match self.last_use {
            LastUse::Any => true,
            LastUse::Unknown => used.is_none(),
            LastUse::OlderThan(days) => used.is_some_and(|used| used < now - Duration::from_secs(days * 86_400)),
        }
    }

    /// Botão "Filtros" com o menu de todos eles.
    pub fn menu(&mut self, ui: &mut egui::Ui, since: Option<SystemTime>) {
        let label = match self.active() {
            0 => "Filtros ▾".to_string(),
            n => format!("Filtros ({n}) ▾"),
        };
        // Fica aberto a cada escolha, para combinar filtros.
        let config = egui::containers::menu::MenuConfig::new()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        egui::containers::menu::MenuButton::new(label).config(config).ui(ui, |ui| {
            ui.set_max_width(280.0);
            ui.label(RichText::new("Último uso").strong());
            for option in LastUse::ALL {
                ui.radio_value(&mut self.last_use, option, option.label());
            }
            let mut note = "Estimativa pelos registros do Windows. Serviços, drivers, componentes e ferramentas de \
                            linha de comando podem não aparecer; o que inicia com o Windows parece sempre recente."
                .to_string();
            if let Some(since) = since {
                note.push_str(&format!(" Há registros desde {}.", day(since)));
            }
            ui.label(RichText::new(note).small().weak());
            ui.separator();
            if ui.add_enabled(self.active() > 0, egui::Button::new("Limpar filtros")).clicked() {
                *self = Self::default();
            }
        });
    }

    /// Uma etiqueta por filtro ativo; clicar nela o retira.
    pub fn chips(&mut self, ui: &mut egui::Ui) {
        if self.last_use != LastUse::Any {
            let text = format!("Último uso: {} ✕", self.last_use.label().to_lowercase());
            if ui.button(text).on_hover_text("Retirar este filtro").clicked() {
                self.last_use = LastUse::Any;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_needs_an_old_record() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(20_000 * 86_400);
        let ago = |days: u64| Some(now - Duration::from_secs(days * 86_400));
        let filters = Filters { last_use: LastUse::OlderThan(90) };

        assert!(filters.matches(ago(91), now));
        assert!(!filters.matches(ago(90), now));
        assert!(!filters.matches(None, now));
        let unknown = Filters { last_use: LastUse::Unknown };
        assert!(unknown.matches(None, now) && !unknown.matches(ago(400), now));
        assert_eq!((Filters::default().active(), filters.active()), (0, 1));
    }
}
