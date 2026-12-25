//! Aparência: fontes do Windows, cores para os temas claro e escuro e componentes repetidos.
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, RichText, Stroke, TextStyle, Theme, vec2};
use std::sync::Arc;

/// Escala de espaçamento: borda da janela, entre blocos e entre itens (o `item_spacing`).
pub const EDGE: i8 = 16;
pub const BLOCK: i8 = 12;
pub const ITEM: i8 = 8;

pub const SEARCH: &str = "\u{E721}";
pub const PACKAGE: &str = "\u{E7B8}";
pub const CLEAN: &str = "\u{E74D}";
pub const HISTORY: &str = "\u{E81C}";
pub const APPS: &str = "\u{E71D}";
pub const STORE: &str = "\u{E719}";
pub const FEATURES: &str = "\u{EA86}";

/// Cores que o egui não nomeia. `accent` e `danger` recebem texto branco.
pub struct Palette {
    pub accent: Color32,
    pub danger: Color32,
    pub surface: Color32,
    pub border: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
}

pub fn palette(dark: bool) -> Palette {
    let rgb = Color32::from_rgb;
    if dark {
        Palette {
            accent: rgb(0x14, 0x7D, 0x8A),
            danger: rgb(0xBE, 0x35, 0x35),
            surface: rgb(0x23, 0x27, 0x2D),
            border: rgb(0x37, 0x3D, 0x46),
            good: rgb(0x5F, 0xD0, 0x8A),
            warn: rgb(0xF2, 0xBC, 0x42),
            bad: rgb(0xFF, 0x8A, 0x80),
        }
    } else {
        Palette {
            accent: rgb(0x0F, 0x72, 0x80),
            danger: rgb(0xB4, 0x23, 0x23),
            surface: rgb(0xFF, 0xFF, 0xFF),
            border: rgb(0xD9, 0xDD, 0xE3),
            good: rgb(0x1B, 0x6E, 0x3C),
            warn: rgb(0x8A, 0x5A, 0x00),
            bad: rgb(0xA8, 0x1C, 0x1C),
        }
    }
}

fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

fn icons() -> FontFamily {
    FontFamily::Name("icons".into())
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |style| apply(style, theme == Theme::Dark));
    }
}

/// Usa as fontes do próprio Windows. Sem elas, ficam as padrão do egui.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = tracewipe::sys::windir().join("Fonts");
    let mut add = |name: &str, files: &[&str]| {
        let data = files.iter().find_map(|file| std::fs::read(dir.join(file)).ok())?;
        fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_owned(data)));
        Some(name.to_owned())
    };
    let regular = add("segoe", &["segoeui.ttf"]);
    let bold = add("segoe-semibold", &["seguisb.ttf"]);
    // Windows 11 e, na falta, Windows 10.
    let glyphs = add("segoe-icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Some(name) = regular {
        proportional.insert(0, name);
    }
    let fallback = proportional.clone();
    // As duas famílias precisam existir mesmo sem os arquivos, senão o egui aborta.
    let with = |first: Option<String>| first.into_iter().chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(semibold(), with(bold));
    fonts.families.insert(icons(), with(glyphs));
    ctx.set_fonts(fonts);
}

fn apply(style: &mut egui::Style, dark: bool) {
    let p = palette(dark);
    let rgb = Color32::from_rgb;
    let body = FontFamily::Proportional;
    style.text_styles = [
        (TextStyle::Heading, FontId::new(20.0, semibold())),
        (TextStyle::Body, FontId::new(14.5, body.clone())),
        (TextStyle::Button, FontId::new(14.0, body.clone())),
        (TextStyle::Small, FontId::new(12.0, body)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = vec2(f32::from(ITEM), f32::from(ITEM));
    style.spacing.menu_margin = Margin::same(ITEM);
    style.spacing.button_padding = vec2(12.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.icon_width = 18.0;

    let (text, weak, window, control, hover) = if dark {
        (rgb(0xE8, 0xEA, 0xED), rgb(0xA3, 0xAA, 0xB4), rgb(0x1A, 0x1D, 0x21), rgb(0x2C, 0x31, 0x38), rgb(0x37, 0x3D, 0x46))
    } else {
        (rgb(0x1B, 0x1F, 0x24), rgb(0x57, 0x60, 0x6C), rgb(0xF5, 0xF6, 0xF8), rgb(0xE9, 0xEC, 0xF0), rgb(0xDD, 0xE2, 0xE8))
    };
    let visuals = &mut style.visuals;
    visuals.panel_fill = window;
    visuals.window_fill = p.surface;
    visuals.window_stroke = Stroke::new(1.0, p.border);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.extreme_bg_color = p.surface;
    visuals.faint_bg_color = if dark { rgb(0x1F, 0x22, 0x28) } else { rgb(0xED, 0xEF, 0xF3) };
    visuals.weak_text_color = Some(weak);
    visuals.hyperlink_color = if dark { rgb(0x5C, 0xC8, 0xD6) } else { p.accent };
    visuals.warn_fg_color = p.warn;
    visuals.error_fg_color = p.bad;
    visuals.selection.bg_fill = if dark { rgb(0x17, 0x4A, 0x53) } else { rgb(0xC5, 0xE6, 0xEA) };
    visuals.selection.stroke = Stroke::new(1.0, if dark { Color32::WHITE } else { rgb(0x06, 0x3F, 0x47) });

    let widgets = &mut visuals.widgets;
    for (widget, fill) in [
        (&mut widgets.noninteractive, window),
        (&mut widgets.inactive, control),
        (&mut widgets.hovered, hover),
        (&mut widgets.active, hover),
        (&mut widgets.open, hover),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.corner_radius = CornerRadius::same(6);
        widget.fg_stroke.color = text;
        widget.bg_stroke = Stroke::new(1.0, p.border);
    }
    widgets.hovered.bg_stroke.color = p.accent;
    widgets.active.bg_stroke.color = p.accent;
    // Caixas de marcar precisam de contorno visível mesmo paradas.
    widgets.inactive.bg_fill = if dark { rgb(0x3A, 0x41, 0x4B) } else { rgb(0xD5, 0xDA, 0xE1) };
}

/// Contorno forte para caixas e opções desmarcadas não parecerem desativadas.
pub fn visible_boxes(ui: &mut egui::Ui) {
    let color = ui.visuals().weak_text_color();
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, color);
}

/// Fundo de um painel da janela, com o respiro pedido.
pub fn page(ui: &egui::Ui, margin: Margin) -> egui::Frame {
    egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(margin)
}

pub fn title(text: impl Into<String>) -> RichText {
    RichText::new(text).family(semibold())
}

pub fn icon(glyph: &str, size: f32) -> RichText {
    RichText::new(glyph).family(icons()).size(size)
}

/// Botão preenchido que ainda reage ao ponteiro (o `Button::fill` congela a cor).
fn filled(ui: &mut egui::Ui, text: &str, color: Color32, width: f32) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for (widget, factor) in [(&mut widgets.inactive, 1.0), (&mut widgets.hovered, 1.15), (&mut widgets.active, 0.8)] {
            let shade = |c: u8| (f32::from(c) * factor).min(255.0) as u8;
            widget.weak_bg_fill = Color32::from_rgb(shade(color.r()), shade(color.g()), shade(color.b()));
            widget.bg_stroke = Stroke::NONE;
            widget.fg_stroke.color = Color32::WHITE;
        }
        // O egui usa `active` para o foco: o contorno mostra onde está quem navega por teclado.
        let outline = if ui.visuals().dark_mode { Color32::WHITE } else { Color32::BLACK };
        ui.visuals_mut().widgets.active.bg_stroke = Stroke::new(2.0, outline);
        ui.add_sized(vec2(width, 34.0), egui::Button::new(title(text)))
    })
    .inner
}

pub fn primary(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    let color = palette(ui.visuals().dark_mode).accent;
    filled(ui, text, color, width)
}

pub fn danger(ui: &mut egui::Ui, text: &str, width: f32) -> egui::Response {
    let color = palette(ui.visuals().dark_mode).danger;
    filled(ui, text, color, width)
}

pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = palette(ui.visuals().dark_mode);
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(EDGE))
        .outer_margin(Margin { top: BLOCK - ITEM, ..Default::default() })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Etiqueta: o texto diz o significado, a cor só reforça.
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(8, 1))
        .show(ui, |ui| ui.label(RichText::new(text).small().color(color)));
}

pub fn empty_state(ui: &mut egui::Ui, glyph: &str, heading: &str, hint: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(48.0);
        ui.label(icon(glyph, 40.0).weak());
        ui.label(title(heading).size(17.0));
        ui.label(RichText::new(hint).weak());
    });
}
