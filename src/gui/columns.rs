//! Colunas da lista de programas, a ordem escolhida pela pessoa e o cabeçalho que ordena e arrasta.
use super::{SortBy, theme};
use eframe::egui::{self, Sense, Stroke, TextStyle, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Col {
    Name,
    LastUse,
    Version,
    Publisher,
    Size,
    Location,
    Date,
    Platform,
    Site,
    Comment,
}

impl Col {
    /// Na ordem padrão.
    const ALL: [Col; 10] = [
        Col::Name,
        Col::LastUse,
        Col::Version,
        Col::Publisher,
        Col::Size,
        Col::Location,
        Col::Date,
        Col::Platform,
        Col::Site,
        Col::Comment,
    ];

    /// Nome gravado em `config.json`.
    pub fn key(self) -> &'static str {
        match self {
            Col::Name => "name",
            Col::LastUse => "last_use",
            Col::Version => "version",
            Col::Publisher => "publisher",
            Col::Size => "size",
            Col::Location => "location",
            Col::Date => "date",
            Col::Platform => "platform",
            Col::Site => "site",
            Col::Comment => "comment",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Col::Name => "Nome",
            Col::LastUse => "Último uso",
            Col::Version => "Versão",
            Col::Publisher => "Empresa",
            Col::Size => "Tamanho",
            Col::Location => "Local",
            Col::Date => "Instalado em",
            Col::Platform => "Plataforma",
            Col::Site => "Site",
            Col::Comment => "Comentário",
        }
    }

    pub fn width(self) -> f32 {
        match self {
            Col::Name => 260.0,
            Col::Location => 220.0,
            Col::Publisher | Col::Comment => 160.0,
            Col::Site => 150.0,
            Col::Size => 112.0,
            Col::LastUse | Col::Date => 110.0,
            Col::Version => 100.0,
            Col::Platform => 80.0,
        }
    }

    pub fn sort(self) -> Option<SortBy> {
        match self {
            Col::Name => Some(SortBy::Name),
            Col::Publisher => Some(SortBy::Publisher),
            Col::Size => Some(SortBy::Size),
            Col::Date => Some(SortBy::Date),
            _ => None,
        }
    }
}

/// Ordem completa a partir da gravada: o nome sempre primeiro, chaves desconhecidas ou repetidas
/// são ignoradas, e a coluna que faltar entra depois da sua vizinha na ordem padrão.
pub fn order(saved: &[String]) -> Vec<Col> {
    let mut order = vec![Col::Name];
    for key in saved {
        if let Some(col) = Col::ALL.into_iter().find(|c| c.key() == key)
            && !order.contains(&col)
        {
            order.push(col);
        }
    }
    for (index, col) in Col::ALL.into_iter().enumerate() {
        if !order.contains(&col) {
            let previous = Col::ALL[index - 1];
            let at = order.iter().position(|c| *c == previous).map_or(order.len(), |i| i + 1);
            order.insert(at, col);
        }
    }
    order
}

/// Leva `dragged` para antes ou depois de `target`. O nome não sai do começo.
pub fn move_column(order: &mut Vec<Col>, dragged: Col, target: Col, after: bool) {
    if dragged == target || dragged == Col::Name {
        return;
    }
    order.retain(|c| *c != dragged);
    let at = order.iter().position(|c| *c == target).map_or(order.len(), |i| i + usize::from(after));
    order.insert(at.max(1), dragged);
}

/// O que a pessoa fez com um título.
pub enum HeaderAction {
    Sort(SortBy),
    Move { dragged: Col, target: Col, after: bool },
}

/// Título que ocupa a célula inteira: clicar ordena, arrastar muda a coluna de lugar.
pub fn header(ui: &mut egui::Ui, col: Col, sort: Option<bool>) -> Option<HeaderAction> {
    let inner = ui.max_rect();
    let margin = ui.visuals().table.cell_margin;
    let cell = inner + margin;
    // O nome se alinha ao texto do botão que há nas linhas.
    let indent = if col == Col::Name { ui.spacing().button_padding.x } else { 0.0 };
    let movable = col != Col::Name;
    let sense = match (col.sort().is_some(), movable) {
        (true, true) => Sense::click_and_drag(),
        (true, false) => Sense::click(),
        _ => Sense::drag(),
    };
    let response = ui.interact(cell, ui.scope_id().with(col.key()), sense);
    let enabled = ui.is_enabled();
    let mark = match sort {
        Some(true) => " ↓",
        Some(false) => " ↑",
        None => "",
    };
    let label = format!("{}{mark}", col.label());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));

    let visuals = ui.visuals().clone();
    let accent = theme::palette(visuals.dark_mode).accent;
    if response.hovered() || response.dragged() {
        ui.painter().rect_filled(cell, 0.0, visuals.widgets.hovered.weak_bg_fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(cell, 0.0, Stroke::new(2.0, accent), egui::StrokeKind::Inside);
    }
    let text = egui::WidgetText::from(theme::title(label.clone()).weak());
    let room = (inner.width() - indent).max(0.0);
    // O modo vem da célula, que só trunca fora da medição do ajuste automático.
    let galley = text.into_galley(ui, None, room, TextStyle::Body);
    let at = pos2(inner.left() + indent, inner.center().y - galley.size().y / 2.0);
    // Reserva a largura do texto, para o ajuste automático da coluna contar o título.
    ui.allocate_exact_size(vec2(indent + galley.size().x, galley.size().y), Sense::hover());
    ui.painter().galley(at, galley, visuals.weak_text_color());

    if movable {
        response.dnd_set_drag_payload(col);
    }
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    let after = ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| p.x > cell.center().x) || col == Col::Name;
    if let Some(dragged) = response.dnd_hover_payload::<Col>()
        && *dragged != col
    {
        let x = if after { cell.right() - 1.5 } else { cell.left() + 1.5 };
        ui.painter().vline(x, cell.y_range(), Stroke::new(3.0, accent));
    }
    if let Some(dragged) = response.dnd_release_payload::<Col>() {
        return Some(HeaderAction::Move { dragged: *dragged, target: col, after });
    }
    let clicked = response.clicked();
    let tip = match (col.sort().is_some(), movable) {
        (true, true) => "Clique para ordenar; arraste para mudar de lugar",
        (true, false) => "Ordenar por esta coluna",
        _ => "Arraste para mudar de lugar",
    };
    response.on_hover_text(tip);
    col.sort().filter(|_| clicked).map(HeaderAction::Sort)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_order_is_completed_and_cleaned() {
        assert_eq!(order(&[]), Col::ALL);
        let saved: Vec<String> = ["size", "nope", "name", "size", "version"].map(String::from).to_vec();
        let order = order(&saved);
        assert_eq!(order.len(), Col::ALL.len());
        assert_eq!(order[0], Col::Name);
        // "Local" não estava gravada: entra logo depois de "Tamanho".
        let size = order.iter().position(|c| *c == Col::Size).unwrap();
        assert_eq!(order[size + 1], Col::Location);
        assert!(order.iter().position(|c| *c == Col::Size) < order.iter().position(|c| *c == Col::Version));
    }

    #[test]
    fn moving_keeps_name_first() {
        let mut order = order(&[]);
        move_column(&mut order, Col::Comment, Col::Version, false);
        assert_eq!(order[2..4], [Col::Comment, Col::Version]);
        move_column(&mut order, Col::Comment, Col::Version, true);
        assert_eq!(order[2..4], [Col::Version, Col::Comment]);
        move_column(&mut order, Col::Site, Col::Name, false);
        assert_eq!(order[..2], [Col::Name, Col::Site]);
        move_column(&mut order, Col::Name, Col::Site, true);
        assert_eq!(order[0], Col::Name);
        assert_eq!(order.len(), Col::ALL.len());
    }
}
