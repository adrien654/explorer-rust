//! Panneau ouvert par le petit bouton Parametres.
use super::theme::{Theme, *};
use crate::app::*;
use eframe::egui::{self, *};

const W: f32 = 384.0;
const PAD: f32 = 16.0;

impl App {
    pub fn options_panel(&mut self, ctx: &egui::Context) {
        let t = self.t;
        let screen = ctx.content_rect();
        // Comme un menu : un clic a cote ferme, sans rien declencher dessous.
        let veil = Area::new(Id::unique("options-veil")).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
            ui.allocate_response(screen.size(), Sense::click_and_drag())
        });
        if veil.inner.clicked() || veil.inner.secondary_clicked() || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.options = false;
            return;
        }
        let top = screen.top() + super::bars::STRIP + 96.0;
        let w = W.min(screen.width() - 16.0);
        let h = 752.0f32.min(screen.bottom() - top - 10.0).max(120.0);
        let r = Rect::from_min_size(pos2(screen.right() - w - 10.0, top), vec2(w, h));
        Area::new(Id::unique("options")).order(Order::Foreground).fixed_pos(r.min).show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let p = ui.painter().clone();
            p.add(epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if t.dark { 110 } else { 50 }) }.as_shape(r, 8));
            p.rect(r, 8, t.menu, Stroke::new(1.0, t.menu_line), StrokeKind::Inside);
            // Reserve la place : sans cela la molette viserait la liste derriere.
            ui.allocate_rect(r, Sense::click_and_drag());
            let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(0.0, 6.0))).id_salt("options-in"));
            ScrollArea::vertical().id_salt("options-scroll").auto_shrink(false).show(&mut c, |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(r.shrink(1.0)));
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                self.options_body(ui, w);
            });
        });
    }

    fn options_body(&mut self, ui: &mut Ui, w: f32) {
        let s = self.set.clone();
        self.update_row(ui, w);
        self.section(ui, w, "Fonctions");
        self.toggle_row(ui, w, "Double volet", "Deux dossiers côte à côte (Ctrl+Maj+D, F6 pour changer)", s.dual, Act::Set(Opt::Dual));
        self.toggle_row(ui, w, "Dossiers dépliables", "Une flèche ouvre le dossier dans la liste Détails", s.tree, Act::Set(Opt::Tree));
        self.toggle_row(ui, w, "Taille des dossiers", "Dans la colonne Taille, sauf sur le réseau", s.folder_sizes, Act::Set(Opt::Sizes));
        self.toggle_row(ui, w, "Recherche instantanée", "Les résultats arrivent pendant la saisie", s.instant, Act::Set(Opt::Instant));
        self.toggle_row(ui, w, "Masquer les fichiers « .nom »", "Comme .git ou .config ; visibles avec les éléments masqués", s.hide_dots, Act::Set(Opt::Dots));
        self.toggle_row(ui, w, "Explorateur par défaut", "Dossiers, lecteurs et Win+E s'ouvrent ici", self.is_default, Act::Default);
        self.section(ui, w, "Thème");
        const PER_ROW: usize = 3;
        let (gap, h) = (8.0, 74.0);
        let cw = (w - 2.0 * PAD - gap * (PER_ROW - 1) as f32) / PER_ROW as f32;
        let (area, _) = ui.allocate_exact_size(vec2(w, SKINS.len().div_ceil(PER_ROW) as f32 * (h + gap)), Sense::hover());
        for (i, (id, name)) in SKINS.iter().enumerate() {
            let at = area.min + vec2(PAD + (i % PER_ROW) as f32 * (cw + gap), (i / PER_ROW) as f32 * (h + gap));
            self.skin_card(ui, Rect::from_min_size(at, vec2(cw, h)), id, name);
        }
        self.section(ui, w, "Affichage");
        self.toggle_row(ui, w, "Extensions de noms de fichiers", "", s.show_ext, Act::Ext);
        self.toggle_row(ui, w, "Éléments masqués", "", s.show_hidden, Act::Hidden);
        self.toggle_row(ui, w, "Affichage compact", "", s.compact, Act::Compact);
        self.toggle_row(ui, w, "Cases à cocher des éléments", "", s.checkboxes, Act::Checkboxes);
        self.toggle_row(ui, w, "Volet de navigation", "", s.nav_pane, Act::NavPane);
        ui.add_space(6.0);
    }

    /// Version installee, et le bouton de mise a jour.
    fn update_row(&mut self, ui: &mut Ui, w: f32) {
        use crate::update::{Update as U, current};
        let t = self.t;
        let (note, label, on) = match &self.update {
            U::Idle => ("Rien n'est vérifié sans votre demande".into(), "Mettre à jour", true),
            U::Checking => ("Recherche sur GitHub…".into(), "Mettre à jour", false),
            U::Latest => ("Vous avez la dernière version".into(), "Revérifier", true),
            U::Ready(r) => (format!("La version {} est disponible", r.version()), "Installer", true),
            U::Loading(n) => (format!("Téléchargement : {n} %"), "Installer", false),
            U::Installing => ("Installation : acceptez la demande de Windows".into(), "Installer", false),
            U::Failed(e) => (e.clone(), "Réessayer", true),
        };
        let (r, _) = ui.allocate_exact_size(vec2(w, 54.0), Sense::hover());
        let b = Rect::from_center_size(pos2(r.right() - PAD - 54.0, r.center().y + 2.0), vec2(108.0, 30.0));
        let line = |y: f32| Rect::from_center_size(pos2(r.center().x, y), vec2(w, 18.0)).with_min_x(r.left() + PAD).with_max_x(b.left() - 8.0);
        let p = ui.painter().clone();
        text(&p, line(r.center().y - 7.0), &format!("Explorateur RS {}", current()), semibold(13.0), t.text, Align::Min);
        text(&p, line(r.center().y + 11.0), &note, font(11.5), t.text2, Align::Min);
        ui.interact(line(r.center().y + 11.0), Id::unique("update-note"), Sense::hover()).on_hover_text(note);
        let (fill, ink) = if on { (t.accent, t.on_accent) } else { (t.btn(false), t.off) };
        p.rect_filled(b, 4, fill);
        let resp = ui.interact(b, Id::unique("update"), if on { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, label));
        if on && resp.hovered() {
            p.rect_filled(b, 4, t.btn(resp.is_pointer_button_down_on()));
        }
        if resp.has_focus() {
            p.rect_stroke(b, 4, Stroke::new(1.5, t.text), StrokeKind::Outside);
        }
        text(&p, b, label, font(12.5), ink, Align::Center);
        if resp.clicked() {
            self.acts.push(Act::Update);
        }
    }

    fn section(&self, ui: &mut Ui, w: f32, s: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
        ui.painter().text(pos2(r.left() + PAD, r.center().y + 2.0), Align2::LEFT_CENTER, s, semibold(13.0), self.t.text);
    }

    /// Apercu miniature du theme, dessine avec ses propres couleurs.
    fn skin_card(&mut self, ui: &Ui, r: Rect, id: &'static str, name: &str) {
        let t = self.t;
        // « Windows 11 » montre ce que donnerait le reglage actuel de Windows.
        let k = Theme::skin(id, self.system_dark, system_accent());
        let on = self.set.skin == id || id == SKINS[0].0 && !SKINS.iter().any(|s| s.0 == self.set.skin);
        let resp = ui.interact(r, Id::unique(("skin", id)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
        let p = ui.painter();
        let b = r.with_max_y(r.bottom() - 21.0);
        p.rect_filled(b, 5, k.content);
        p.rect_filled(b.with_max_y(b.top() + 11.0), CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 }, k.strip);
        for (i, len) in [0.55, 0.4, 0.62].into_iter().enumerate() {
            let y = b.top() + 20.0 + i as f32 * 11.0;
            if i == 1 {
                p.rect_filled(Rect::from_min_max(pos2(b.left() + 5.0, y - 5.0), pos2(b.right() - 5.0, y + 5.0)), 2, k.sel);
            }
            p.rect_filled(Rect::from_center_size(pos2(b.left() + 13.0, y), vec2(6.0, 6.0)), 1, k.accent);
            let x = b.left() + 21.0;
            p.hline(x..=x + (b.width() - 30.0) * len, y, Stroke::new(2.0, if i == 1 { k.text } else { k.text2 }));
        }
        let edge = if on { Stroke::new(2.0, t.icon_accent) } else { Stroke::new(1.0, if resp.hovered() || resp.has_focus() { t.text2 } else { t.menu_line }) };
        p.rect_stroke(b, 5, edge, StrokeKind::Outside);
        text(p, Rect::from_min_max(pos2(r.left(), b.bottom() + 3.0), r.max), name, if on { semibold(12.0) } else { font(12.0) }, t.text, Align::Center);
        if resp.clicked() {
            self.acts.push(Act::Skin(id));
        }
    }

    fn toggle_row(&mut self, ui: &mut Ui, w: f32, name: &str, note: &str, on: bool, act: Act) {
        let t = self.t;
        let (r, resp) = ui.allocate_exact_size(vec2(w, if note.is_empty() { 34.0 } else { 46.0 }), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Switch, true, on, name));
        let p = ui.painter();
        let row = r.shrink2(vec2(6.0, 1.0));
        if resp.hovered() {
            p.rect_filled(row, 4, t.btn(resp.is_pointer_button_down_on()));
        }
        if resp.has_focus() {
            p.rect_stroke(row, 4, Stroke::new(1.5, t.text), StrokeKind::Inside);
        }
        let line = |y: f32| Rect::from_center_size(pos2(r.center().x, y), vec2(w, 18.0)).with_min_x(r.left() + PAD).with_max_x(r.right() - PAD - 50.0);
        if note.is_empty() {
            text(p, line(r.center().y), name, font(12.5), t.text, Align::Min);
        } else {
            text(p, line(r.center().y - 9.0), name, font(12.5), t.text, Align::Min);
            text(p, line(r.center().y + 9.0), note, font(11.5), t.text2, Align::Min);
        }
        let b = Rect::from_center_size(pos2(r.right() - PAD - 20.0, r.center().y), vec2(38.0, 19.0));
        let (fill, edge, dot) = if on { (t.accent, t.accent, t.on_accent) } else { (Color32::TRANSPARENT, t.text2, t.text2) };
        p.rect(b, 10, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
        p.circle_filled(pos2(if on { b.right() - 9.5 } else { b.left() + 9.5 }, b.center().y), 5.5, dot);
        if resp.clicked() {
            self.acts.push(act);
        }
    }
}
