//! Couleurs (relevees sur l'Explorateur de Windows 11), polices et icones.
use eframe::egui::{self, *};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub strip: Color32,
    pub bar: Color32,
    pub field: Color32,
    pub field_edit: Color32,
    pub content: Color32,
    pub status: Color32,
    pub line: Color32,
    pub sep: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub off: Color32,
    pub hover: Color32,
    pub sel: Color32,
    pub sel_hover: Color32,
    pub accent: Color32,
    pub icon_accent: Color32,
    pub menu: Color32,
    pub menu_line: Color32,
    pub scroll: Color32,
    pub track: Color32,
    /// Lisible par-dessus la couleur d'accentuation.
    pub on_accent: Color32,
}

/// Themes proposes : (identifiant, nom). Le premier suit Windows.
pub const SKINS: [(&str, &str); 10] = [
    ("windows", "Windows 11"),
    ("clair", "Windows clair"),
    ("sombre", "Windows sombre"),
    ("nuit", "Noir profond"),
    ("nord", "Nord"),
    ("dracula", "Dracula"),
    ("catppuccin", "Catppuccin"),
    ("gruvbox", "Gruvbox"),
    ("solarized", "Solarized clair"),
    ("contraste", "Contraste élevé"),
];

const fn g(v: u8) -> Color32 {
    Color32::from_rgb(v, v, v)
}

/// Palette ecrite dans l'ordre des champs, de `strip` a `track`.
fn palette(dark: bool, v: [u32; 20]) -> Theme {
    let c = |i: usize| Color32::from_rgb((v[i] >> 16) as u8, (v[i] >> 8) as u8, v[i] as u8);
    let on_accent = if contrast(c(13), Color32::WHITE) >= 4.5 { Color32::WHITE } else { Color32::BLACK };
    Theme {
        dark,
        strip: c(0),
        bar: c(1),
        field: c(2),
        field_edit: c(3),
        content: c(4),
        status: c(5),
        line: c(6),
        sep: c(7),
        text: c(8),
        text2: c(9),
        off: c(10),
        hover: c(11),
        sel: c(12),
        accent: c(13),
        sel_hover: c(14),
        icon_accent: c(15),
        menu: c(16),
        menu_line: c(17),
        scroll: c(18),
        track: c(19),
        on_accent,
    }
}

/// Rapport de contraste WCAG entre deux couleurs opaques.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let l = |c: Color32| {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    };
    let (a, b) = (l(a), l(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Theme {
    /// `system_dark` : choix fait dans les Parametres de Windows.
    pub fn skin(id: &str, system_dark: bool, accent: Color32) -> Self {
        #[rustfmt::skip]
        let t = match id {
            "clair" => Theme::new(false, accent),
            "sombre" => Theme::new(true, accent),
            "nuit" => Theme { accent, on_accent: Color32::WHITE, ..palette(true, [
                0x000000, 0x0F0F0F, 0x1C1C1C, 0x000000, 0x000000, 0x000000, 0x262626, 0x4A4A4A, 0xFFFFFF, 0xBDBDBD,
                0x6A6A6A, 0x1A1A1A, 0x262626, 0x0078D4, 0x303030, 0x4CC2FF, 0x141414, 0x333333, 0x8A8A8A, 0x3A3A3A]) },
            "nord" => palette(true, [
                0x242933, 0x3B4252, 0x434C5E, 0x2E3440, 0x2E3440, 0x2B303B, 0x434C5E, 0x6C7A96, 0xECEFF4, 0xCDD4E1,
                0x76829B, 0x3B4252, 0x45566E, 0x88C0D0, 0x4C5F7A, 0x88C0D0, 0x3B4252, 0x4C566A, 0x8A96AD, 0x4C566A]),
            "dracula" => palette(true, [
                0x21222C, 0x343746, 0x44475A, 0x21222C, 0x282A36, 0x242631, 0x44475A, 0x6272A4, 0xF8F8F2, 0xC6C8DA,
                0x7D83A5, 0x343746, 0x44475A, 0xBD93F9, 0x50546B, 0x8BE9FD, 0x343746, 0x565A75, 0x9398B8, 0x565A75]),
            "catppuccin" => palette(true, [
                0x11111B, 0x313244, 0x45475A, 0x181825, 0x1E1E2E, 0x181825, 0x313244, 0x585B70, 0xCDD6F4, 0xBAC2DE,
                0x7F849C, 0x2A2B3C, 0x3A3C52, 0x89B4FA, 0x45475A, 0x89DCEB, 0x313244, 0x45475A, 0x7F849C, 0x45475A]),
            "gruvbox" => palette(true, [
                0x1D2021, 0x3C3836, 0x504945, 0x1D2021, 0x282828, 0x242424, 0x3C3836, 0x7C6F64, 0xEBDBB2, 0xD5C4A1,
                0x928374, 0x32302F, 0x504945, 0xFE8019, 0x5C534D, 0x8EC07C, 0x3C3836, 0x665C54, 0xA89984, 0x665C54]),
            "solarized" => palette(false, [
                0xDDD6C1, 0xEEE8D5, 0xFDF6E3, 0xFDF6E3, 0xFDF6E3, 0xEEE8D5, 0xDDD6C1, 0xC5BFA9, 0x073642, 0x4F626A,
                0x93A1A1, 0xF3ECD9, 0xD5E6EA, 0x1F74B0, 0xC6DDE4, 0x1F74B0, 0xFBF4E0, 0xD6CFB9, 0x839496, 0xDDD6C1]),
            "contraste" => palette(true, [
                0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0x000000, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF, 0xFFFFFF,
                0xB0B0B0, 0x2B2B2B, 0x0B4A8F, 0xFFD700, 0x125EB0, 0xFFD700, 0x000000, 0xFFFFFF, 0xFFFFFF, 0x5A5A5A]),
            _ => Theme::new(system_dark, accent),
        };
        t
    }
    pub fn new(dark: bool, accent: Color32) -> Self {
        if dark {
            Theme {
                dark,
                strip: g(0x20),
                bar: g(0x2C),
                field: g(0x38),
                field_edit: g(0x1F),
                content: g(0x19),
                status: g(0x1C),
                line: g(0x3A),
                sep: g(0x60),
                text: g(0xFF),
                text2: g(0xC5),
                off: g(0x6A),
                hover: g(0x2D),
                sel: g(0x37),
                sel_hover: g(0x41),
                accent,
                icon_accent: Color32::from_rgb(0x4C, 0xC2, 0xFF),
                menu: g(0x2C),
                menu_line: g(0x45),
                scroll: g(0x93),
                track: g(0xE6),
                on_accent: Color32::WHITE,
            }
        } else {
            Theme {
                dark,
                strip: g(0xE8),
                bar: g(0xF9),
                field: g(0xFF),
                field_edit: g(0xFF),
                content: g(0xFF),
                status: g(0xF9),
                line: g(0xE5),
                sep: g(0xC8),
                text: g(0x1B),
                text2: g(0x5C),
                off: g(0xA6),
                hover: g(0xF0),
                sel: Color32::from_rgb(0xD9, 0xEB, 0xF9),
                sel_hover: Color32::from_rgb(0xCC, 0xE4, 0xF7),
                accent,
                icon_accent: Color32::from_rgb(0x00, 0x67, 0xC0),
                menu: g(0xFB),
                menu_line: g(0xDC),
                scroll: g(0x8A),
                track: g(0xE6),
                on_accent: Color32::WHITE,
            }
        }
    }
    /// Survol d'un bouton pose sur une barre.
    pub fn btn(&self, down: bool) -> Color32 {
        let a = if down { 10 } else { 18 };
        if self.dark { Color32::from_white_alpha(a) } else { Color32::from_black_alpha(a) }
    }
}

/// Couleur d'accentuation choisie dans les Parametres de Windows.
pub fn system_accent() -> Color32 {
    match crate::shell::util::reg_dword(r"Software\Microsoft\Windows\DWM", "AccentColor") {
        Some(v) => Color32::from_rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8),
        None => Color32::from_rgb(0x00, 0x78, 0xD4),
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let read = |names: &[&str]| names.iter().find_map(|n| std::fs::read(format!("{dir}{n}")).ok());
    let mut f = FontDefinitions::default();
    let mut add = |key: &str, data: Option<Vec<u8>>, wght: Option<f32>, fam: FontFamily| {
        // Une police absente laisse simplement la police par defaut en place.
        if let Some(d) = data {
            let mut fd = FontData::from_owned(d);
            if let Some(w) = wght {
                fd.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", w)]);
            }
            f.font_data.insert(key.into(), Arc::new(fd));
            f.families.entry(fam).or_default().insert(0, key.into());
        }
    };
    add("symbols", read(&["seguisym.ttf"]), None, FontFamily::Proportional);
    add("segoe", read(&["segoeui.ttf", "SegUIVar.ttf"]), None, FontFamily::Proportional);
    add("mono", read(&["CascadiaMono.ttf", "consola.ttf"]), None, FontFamily::Monospace);
    add("semibold", read(&["seguisb.ttf", "segoeuib.ttf"]), None, FontFamily::Name("semibold".into()));
    add("icons", read(&["SegoeIcons.ttf", "segmdl2.ttf"]), None, FontFamily::Name("icons".into()));
    let base = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    // Chaque famille nommee doit exister et avoir des replis, sinon egui panique.
    for n in ["semibold", "icons"] {
        f.families.entry(FontFamily::Name(n.into())).or_default().extend(base.iter().cloned());
    }
    ctx.set_fonts(f);
}

pub fn apply_style(ctx: &egui::Context, t: &Theme) {
    let mut v = if t.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = t.content;
    v.window_fill = t.menu;
    v.override_text_color = Some(t.text);
    v.selection.bg_fill = t.accent;
    v.selection.stroke = Stroke::new(1.0, t.on_accent);
    v.extreme_bg_color = t.field_edit;
    v.window_stroke = Stroke::new(1.0, t.menu_line);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(4);
    v.widgets.inactive.fg_stroke.color = t.scroll;
    v.widgets.hovered.fg_stroke.color = t.scroll;
    v.widgets.active.fg_stroke.color = t.scroll;
    ctx.set_visuals_of(egui::Theme::Dark, v.clone());
    ctx.set_visuals_of(egui::Theme::Light, v);
    ctx.all_styles_mut(|s| {
        s.interaction.tooltip_delay = 0.6;
        s.interaction.selectable_labels = false;
        s.spacing.scroll = style::ScrollStyle {
            floating: true,
            bar_width: 7.0,
            floating_width: 2.5,
            floating_allocated_width: 0.0,
            handle_min_length: 28.0,
            bar_inner_margin: 2.0,
            bar_outer_margin: 2.0,
            foreground_color: true,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.0,
            dormant_handle_opacity: 0.75,
            active_handle_opacity: 0.85,
            interact_handle_opacity: 1.0,
            ..style::ScrollStyle::floating()
        };
        s.text_styles.insert(TextStyle::Body, font(12.0));
        s.text_styles.insert(TextStyle::Button, font(12.0));
    });
}

pub fn font(s: f32) -> FontId {
    FontId::new(s, FontFamily::Proportional)
}
pub fn semibold(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("semibold".into()))
}
pub fn glyphs(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("icons".into()))
}

pub mod gl {
    pub const BACK: &str = "\u{e72b}";
    pub const FORWARD: &str = "\u{e72a}";
    pub const UP: &str = "\u{e74a}";
    pub const REFRESH: &str = "\u{e72c}";
    pub const STOP: &str = "\u{e711}";
    pub const SEARCH: &str = "\u{e721}";
    pub const RIGHT: &str = "\u{e76c}";
    pub const DOWN: &str = "\u{e70d}";
    pub const CHEVRON_UP: &str = "\u{e70e}";
    pub const CLOSE: &str = "\u{e8bb}";
    pub const MIN: &str = "\u{e921}";
    pub const MAX: &str = "\u{e922}";
    pub const RESTORE: &str = "\u{e923}";
    pub const ADD: &str = "\u{e710}";
    pub const PIN: &str = "\u{e841}";
    pub const PIN_LINE: &str = "\u{e718}";
    pub const UNPIN: &str = "\u{e77a}";
    pub const MORE: &str = "\u{e712}";
    pub const PC: &str = "\u{e7f4}";
    pub const CHECK: &str = "\u{e73e}";
    pub const FOLDER: &str = "\u{e8b7}";
    pub const DOC: &str = "\u{e8a5}";
    pub const OPEN: &str = "\u{e8e5}";
    pub const OPEN_WITH: &str = "\u{e7ac}";
    pub const NEW_TAB: &str = "\u{e8a7}";
    pub const NEW_WINDOW: &str = "\u{e78b}";
    pub const ZIP: &str = "\u{f012}";
    pub const LINK: &str = "\u{e71b}";
    pub const PROPS: &str = "\u{e90f}";
    pub const TERMINAL: &str = "\u{e756}";
    pub const UNDO: &str = "\u{e7a7}";
    pub const SELECT_ALL: &str = "\u{e8b3}";
    pub const INFO: &str = "\u{e946}";
    pub const WARN: &str = "\u{e7ba}";
    pub const GEAR: &str = "\u{e713}";
    pub const EYE: &str = "\u{e890}";
    pub const GRID: &str = "\u{e80a}";
    pub const TILES: &str = "\u{e8a9}";
    pub const LIST: &str = "\u{e8fd}";
    pub const PICTURE: &str = "\u{e8b9}";
    pub const GROUP: &str = "\u{f168}";
}

/// Pictogrammes a deux tons de la barre de commandes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ic {
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Share,
    Delete,
    Sort,
    View,
    Pane,
    Dual,
    G(&'static str),
}

/// Dessine `ic` dans un carre de 16 points centre sur `c`.
pub fn icon(p: &Painter, c: Pos2, ic: Ic, t: &Theme, enabled: bool) {
    let ppp = p.pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    let o = pos2(snap(c.x - 8.0), snap(c.y - 8.0));
    let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.38) };
    let (fg, ac) = (dim(t.text), dim(t.icon_accent));
    let w = 1.1;
    let (sf, sa) = (Stroke::new(w, fg), Stroke::new(w, ac));
    let at = |x: f32, y: f32| o + vec2(x, y);
    let r = |x: f32, y: f32, x2: f32, y2: f32| Rect::from_min_max(at(x, y), at(x2, y2));
    let line = |v: &[(f32, f32)], s: Stroke| {
        p.line(v.iter().map(|(x, y)| at(*x, *y)).collect(), s);
    };
    let boxed = |q: Rect, rad: u8, s: Stroke| {
        p.rect_stroke(q, rad, s, StrokeKind::Middle);
    };
    match ic {
        Ic::New => {
            p.circle_stroke(at(8.0, 8.0), 7.0, sf);
            line(&[(8.0, 4.8), (8.0, 11.2)], sa);
            line(&[(4.8, 8.0), (11.2, 8.0)], sa);
        }
        Ic::Cut => {
            line(&[(4.0, 1.0), (10.6, 10.8)], sf);
            line(&[(12.0, 1.0), (5.4, 10.8)], sf);
            p.circle_stroke(at(4.0, 12.7), 2.2, sa);
            p.circle_stroke(at(12.0, 12.7), 2.2, sa);
        }
        Ic::Copy => {
            line(&[(4.2, 4.0), (3.0, 4.0), (1.8, 5.2), (1.8, 13.2), (3.2, 14.6), (9.4, 14.6), (10.6, 13.6)], sf);
            boxed(r(5.2, 1.4, 14.2, 12.0), 2, sa);
        }
        Ic::Paste => {
            line(&[(5.2, 2.8), (2.6, 2.8), (2.6, 14.6), (6.6, 14.6)], sf);
            line(&[(10.4, 2.8), (12.6, 2.8), (12.6, 4.8)], sf);
            boxed(r(5.2, 1.2, 10.2, 3.9), 1, sf);
            boxed(r(8.2, 6.4, 14.4, 14.8), 1, sa);
        }
        Ic::Rename => {
            line(&[(8.6, 3.2), (3.0, 3.2), (1.4, 4.8), (1.4, 11.2), (3.0, 12.8), (8.6, 12.8)], sa);
            line(&[(13.0, 3.2), (14.6, 4.8), (14.6, 11.2), (13.0, 12.8)], sa);
            line(&[(3.8, 10.4), (6.0, 5.4), (8.2, 10.4)], sf);
            line(&[(4.6, 8.9), (7.4, 8.9)], sf);
            line(&[(10.8, 1.2), (10.8, 14.8)], sf);
            line(&[(9.2, 1.0), (12.4, 1.0)], sf);
            line(&[(9.2, 15.0), (12.4, 15.0)], sf);
        }
        Ic::Share => {
            line(&[(6.0, 3.4), (3.2, 3.4), (1.8, 4.8), (1.8, 13.0), (3.2, 14.4), (11.4, 14.4), (12.8, 13.0), (12.8, 11.4)], sf);
            line(&[(10.2, 1.4), (14.8, 5.6), (10.2, 9.8), (10.2, 7.4), (7.6, 7.6), (5.2, 10.2), (6.2, 6.0), (10.2, 3.8), (10.2, 1.4)], sa);
        }
        Ic::Delete => {
            line(&[(1.6, 3.6), (14.4, 3.6)], sf);
            line(&[(5.8, 3.4), (5.8, 2.4), (6.8, 1.4), (9.2, 1.4), (10.2, 2.4), (10.2, 3.4)], sf);
            line(&[(3.0, 3.8), (3.9, 13.4), (5.2, 14.6), (10.8, 14.6), (12.1, 13.4), (13.0, 3.8)], sf);
            line(&[(6.6, 6.6), (6.6, 11.6)], sf);
            line(&[(9.4, 6.6), (9.4, 11.6)], sf);
        }
        Ic::Sort => {
            line(&[(4.4, 14.4), (4.4, 1.8)], sf);
            line(&[(1.0, 5.2), (4.4, 1.6), (7.8, 5.2)], sf);
            line(&[(11.4, 1.6), (11.4, 14.2)], sa);
            line(&[(8.0, 10.8), (11.4, 14.4), (14.8, 10.8)], sa);
        }
        Ic::View => {
            for y in [2.6, 6.2, 9.8, 13.4] {
                line(&[(0.6, y), (15.4, y)], sf);
            }
        }
        Ic::Pane => {
            boxed(r(0.8, 2.2, 15.2, 13.8), 2, sf);
            boxed(r(9.6, 2.2, 15.2, 13.8), 2, sa);
            line(&[(11.4, 5.4), (13.4, 5.4)], sa);
            line(&[(11.4, 8.0), (13.4, 8.0)], sa);
        }
        Ic::Dual => {
            boxed(r(0.8, 2.2, 15.2, 13.8), 2, sf);
            line(&[(8.0, 2.2), (8.0, 13.8)], sa);
        }
        Ic::G(s) => {
            p.text(at(8.0, 8.0), Align2::CENTER_CENTER, s, glyphs(15.0), fg);
        }
    }
}

/// Texte sur une ligne, coupe par « … » ; renvoie la largeur occupee.
pub fn text(p: &Painter, rect: Rect, s: &str, f: FontId, c: Color32, align: Align) -> f32 {
    let galley = elided(p, s, f, c, rect.width().max(0.0), 1);
    let x = match align {
        Align::Min => rect.left(),
        Align::Center => rect.center().x - galley.size().x / 2.0,
        Align::Max => rect.right() - galley.size().x,
    };
    let y = rect.center().y - galley.size().y / 2.0;
    let w = galley.size().x;
    p.galley(pos2(x, y), galley, c);
    w
}

pub fn elided(p: &Painter, s: &str, f: FontId, c: Color32, w: f32, rows: usize) -> Arc<Galley> {
    // Un nom de fichier peut contenir des sauts de ligne via WSL ou le reseau.
    let clean = if s.contains(['\n', '\r', '\t']) { s.replace(['\n', '\r', '\t'], " ") } else { s.into() };
    let mut j = egui::text::LayoutJob::simple_singleline(clean, f, c);
    j.wrap = egui::text::TextWrapping { max_width: w, max_rows: rows, break_anywhere: rows == 1, overflow_character: Some('…') };
    p.layout_job(j)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_skin_is_readable() {
        for (id, _) in &SKINS[3..] {
            let t = Theme::skin(id, true, Color32::from_rgb(0, 0x78, 0xD4));
            for (n, bg) in [("strip", t.strip), ("bar", t.bar), ("content", t.content), ("status", t.status), ("hover", t.hover), ("sel", t.sel), ("sel_hover", t.sel_hover), ("menu", t.menu), ("field", t.field)] {
                assert!(contrast(t.text, bg) >= 4.5, "{id} : texte sur {n} {}", contrast(t.text, bg));
                assert!(contrast(t.text2, bg) >= 4.0, "{id} : texte secondaire sur {n} {}", contrast(t.text2, bg));
            }
            assert!(contrast(t.on_accent, t.accent) >= 4.0, "{id} : accent");
        }
    }
    #[test]
    fn default_is_the_system_theme() {
        let a = Color32::from_rgb(1, 2, 3);
        for (id, dark) in [("windows", true), ("windows", false), ("inconnu", true)] {
            let (x, y) = (Theme::skin(id, dark, a), Theme::new(dark, a));
            assert!(x.dark == y.dark && x.content == y.content && x.accent == a);
        }
        assert_eq!(crate::settings::Settings::default().skin, SKINS[0].0);
    }
}
