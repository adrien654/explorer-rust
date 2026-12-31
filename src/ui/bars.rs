//! Onglets, barre de navigation, barre de commandes, barre d'etat.
use super::menu::*;
use super::theme::*;
use crate::app::*;
use crate::fs::{Key, Mode, size_short};
use crate::loc::Loc;
use crate::settings::Pane;
use crate::shell::{chrome, clipboard};
use eframe::egui::{self, *};
use std::sync::atomic::Ordering::Relaxed;

pub const STRIP: f32 = 41.0;
const NAV: f32 = 48.0;
const CMD: f32 = 46.0;
const STATUS: f32 = 26.0;

fn rect(l: f32, t: f32, r: f32, b: f32) -> Rect {
    Rect::from_min_max(pos2(l, t), pos2(r, b))
}

impl App {
    pub fn show(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let t = self.t;
        let p = ui.painter().clone();
        p.rect_filled(full, 0, t.content);
        let strip = rect(full.left(), full.top(), full.right(), full.top() + STRIP);
        let nav = rect(full.left(), strip.bottom(), full.right(), strip.bottom() + NAV);
        let cmd = rect(full.left(), nav.bottom(), full.right(), nav.bottom() + CMD);
        let status = rect(full.left(), full.bottom() - STATUS, full.right(), full.bottom());
        let mut body = rect(full.left(), cmd.bottom(), full.right(), status.top());

        let mouse = self.ctx.input(|i| (i.pointer.button_clicked(PointerButton::Extra1), i.pointer.button_clicked(PointerButton::Extra2)));
        if mouse.0 {
            self.acts.push(Act::Back);
        }
        if mouse.1 {
            self.acts.push(Act::Forward);
        }
        if let Some(d) = &mut self.drag {
            d.target = None;
        }

        // Le volet clique prend la main avant tout le reste de l'image.
        let dual = self.sync_panes();
        self.tab_strip(ui, strip);
        self.nav_bar(ui, nav);
        self.command_bar(ui, cmd);
        self.status_bar(ui, status);
        // Volet de navigation masque quand la fenetre est tres etroite.
        if self.set.nav_pane && full.width() > 560.0 {
            let w = self.set.nav_width.min(full.width() * 0.5);
            let r = Rect::from_min_size(body.min, vec2(w, body.height()));
            self.nav_pane(ui, r);
            p.vline(r.right(), r.y_range(), Stroke::new(1.0, t.line.gamma_multiply(0.6)));
            if let Some(x) = splitter(ui, "nav-split", r.right(), r.y_range()) {
                self.set.nav_width = (x - full.left()).clamp(100.0, 600.0);
            }
            body.min.x = r.right() + 1.0;
        }
        if self.set.pane != Pane::None && body.width() > 480.0 {
            let w = self.set.pane_width.min(body.width() * 0.6);
            let r = rect(body.right() - w, body.top(), body.right(), body.bottom());
            self.details_pane(ui, r);
            p.vline(r.left(), r.y_range(), Stroke::new(1.0, t.line.gamma_multiply(0.6)));
            if let Some(x) = splitter(ui, "pane-split", r.left(), r.y_range()) {
                self.set.pane_width = (body.right() - x).clamp(200.0, 800.0);
            }
            body.max.x = r.left();
        }
        if dual && body.width() > 420.0 { self.two_panes(ui, body) } else { self.content(ui, body) }
        self.overlays(ui, full, body);
    }

    fn two_panes(&mut self, ui: &mut Ui, body: Rect) {
        let t = self.t;
        let Some((ids, mut side)) = self.panes else { return self.content(ui, body) };
        let mid = body.left() + (body.width() * self.set.split).clamp(200.0, body.width() - 200.0).round();
        let r = [body.with_max_x(mid), body.with_min_x(mid + 1.0)];
        let (press, at) = ui.input(|i| (i.pointer.any_pressed() || i.zoom_delta() != 1.0, i.pointer.latest_pos()));
        let index = |s: &Self, id| s.tabs.iter().position(|t| t.id == id);
        if press && self.menu.is_none() && !self.options && at.is_some_and(|p| r[1 - side].contains(p) && (p.x - mid).abs() > 3.0)
            && let Some(i) = index(self, ids[1 - side])
        {
            side = 1 - side;
            self.active = i;
            self.panes = Some((ids, side));
        }
        for k in 0..2 {
            let Some(i) = index(self, ids[k]) else { continue };
            // Le contenu d'un volet se dessine comme si son onglet etait actif.
            let was = std::mem::replace(&mut self.active, i);
            let (head, rest) = r[k].split_top_bottom_at_y(r[k].top() + 27.0);
            self.pane_head(ui, head, ids[1 - k], k == side);
            self.content(ui, rest);
            self.active = was;
        }
        ui.painter().vline(mid + 0.5, body.y_range(), Stroke::new(1.0, t.line));
        if let Some(x) = splitter(ui, "dual-split", mid, body.y_range()) {
            self.set.split = ((x - body.left()) / body.width()).clamp(0.15, 0.85);
        }
    }

    fn pane_head(&mut self, ui: &Ui, r: Rect, other: u64, on: bool) {
        let t = self.t;
        let p = ui.painter().with_clip_rect(r);
        p.rect_filled(r, 0, if on { t.sel } else { t.status });
        if on {
            p.hline(r.x_range(), r.bottom() - 1.0, Stroke::new(2.0, t.accent));
        }
        let loc = self.tab().loc.clone();
        let id = self.tab().id;
        let title = match (&self.tab().search, &loc) {
            (Some(q), _) => format!("{q} - Résultats de la recherche"),
            (None, Loc::Dir(d)) => d.display().to_string(),
            (None, l) => self.title(l),
        };
        let resp = ui.interact(r.with_max_x(r.right() - 30.0), Id::unique(("pane-head", id)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, &title));
        self.loc_icon(&p, &loc, pos2(r.left() + 17.0, r.center().y - 0.5), 16.0);
        text(&p, rect(r.left() + 32.0, r.top(), r.right() - 34.0, r.bottom() - 1.0), &title, font(12.0), if on { t.text } else { t.text2 }, Align::Min);
        let x = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y - 0.5), vec2(24.0, 20.0));
        let rx = ui.interact(x, Id::unique(("pane-x", id)), Sense::click());
        rx.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Fermer ce volet"));
        if rx.hovered() {
            p.rect_filled(x, 4, t.btn(rx.is_pointer_button_down_on()));
        }
        p.text(x.center(), Align2::CENTER_CENTER, gl::CLOSE, glyphs(8.0), t.text);
        // L'onglet reste ouvert : seul le deuxieme volet disparait.
        if rx.on_hover_text("Fermer ce volet").clicked() {
            self.acts.extend([Act::Select(other), Act::Set(Opt::Dual)]);
        }
    }

    fn tab_strip(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let p = ui.painter().clone();
        p.rect_filled(r, 0, t.strip);
        let caption = 46.0 * 3.0;
        let n = self.tabs.len() as f32;
        let room = r.width() - caption - 60.0 - 10.0;
        let w = (room / n).clamp(46.0, 240.0);
        let mut solid = vec![];
        let mut x = r.left() + 10.0;
        let hits = room + 10.0;
        for i in 0..self.tabs.len() {
            if x + w > r.left() + hits + 10.0 {
                break;
            }
            let (id, loc) = (self.tabs[i].id, self.tabs[i].loc.clone());
            let on = i == self.active;
            let b = rect(x, r.top() + 10.0, x + w, r.bottom());
            x += w;
            let resp = ui.interact(b, Id::unique(("tab", id)), Sense::click_and_drag());
            let title = match &self.tabs[i].search {
                Some(q) => format!("{q} - Résultats de la recherche"),
                None => self.title(&loc),
            };
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, &title));
            if on {
                p.rect_filled(b, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, t.bar);
            } else if resp.hovered() || resp.contains_pointer() || self.panes.is_some_and(|p| p.0.contains(&id)) {
                p.rect_filled(b.shrink2(vec2(2.0, 0.0)).with_max_y(b.bottom() - 4.0), 6, t.btn(false));
            } else if i + 1 != self.active {
                p.vline(b.right(), rect(0.0, b.top() + 8.0, 0.0, b.bottom() - 10.0).y_range(), Stroke::new(1.0, t.line));
            }
            let cy = b.center().y - 0.5;
            if w > 70.0 || !on {
                self.loc_icon(&p, &loc, pos2(b.left() + 16.0, cy), 16.0);
            }
            let close = Rect::from_center_size(pos2(b.right() - 20.0, cy), vec2(26.0, 24.0));
            let show_close = on || w > 110.0;
            let tr = rect(b.left() + 34.0, b.top(), if show_close { close.left() - 4.0 } else { b.right() - 6.0 }, b.bottom() - 1.0);
            if tr.width() > 14.0 {
                text(&p, tr, &title, if on { semibold(12.0) } else { font(12.0) }, if on { t.text } else { t.text2 }, Align::Min);
            }
            if show_close {
                let c = ui.interact(close, Id::unique(("tab-x", id)), Sense::click());
                c.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Fermer l'onglet"));
                if c.hovered() {
                    p.rect_filled(close, 4, t.btn(c.is_pointer_button_down_on()));
                }
                p.text(close.center(), Align2::CENTER_CENTER, gl::CLOSE, glyphs(9.0), t.text);
                if c.on_hover_text("Fermer l'onglet (Ctrl+W)").clicked() {
                    self.acts.push(Act::CloseTab(id));
                }
            }
            if resp.is_pointer_button_down_on() && !on && ui.input(|i| i.pointer.primary_pressed()) {
                self.acts.push(Act::Select(id));
            }
            if resp.clicked_by(PointerButton::Middle) {
                self.acts.push(Act::CloseTab(id));
            }
            if resp.secondary_clicked()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                self.menu = Some(Menu::new(
                    pos,
                    vec![
                        item("Fermer l'onglet", None, Act::CloseTab(id)).keys("Ctrl+W"),
                        item("Fermer les autres onglets", None, Act::CloseOthers(id)).on(self.tabs.len() > 1),
                        sep(),
                        item("Dupliquer l'onglet", None, Act::Tab(loc.clone())),
                        item("Ouvrir dans une nouvelle fenêtre", None, Act::Window(Some(loc.clone()))),
                    ],
                ));
            }
            // Reordonner en glissant.
            if resp.dragged_by(PointerButton::Primary)
                && let Some(px) = resp.interact_pointer_pos()
            {
                let j = (((px.x - r.left() - 10.0) / w).floor().max(0.0) as usize).min(self.tabs.len() - 1);
                if j != i && on {
                    self.tabs.swap(i, j);
                    self.active = j;
                }
            }
            // Deposer des fichiers sur un onglet : on l'active au survol.
            if self.drag.is_some() && ui.input(|i| i.pointer.latest_pos().is_some_and(|q| b.contains(q))) {
                if !on {
                    self.acts.push(Act::Select(id));
                }
                self.drop_target(&loc);
            }
            solid.push(b);
        }
        let plus = Rect::from_center_size(pos2(x + 23.0, r.top() + 26.0), vec2(32.0, 26.0));
        if self.flat(ui, plus, "Ajouter un nouvel onglet", "Ajouter un nouvel onglet (Ctrl+T)", true) {
            self.acts.push(Act::Tab(Loc::Home));
        }
        p.text(plus.center(), Align2::CENTER_CENTER, gl::ADD, glyphs(12.0), t.text);
        solid.push(plus);

        // Boutons de fenetre ; Agrandir est gere par Windows (menu Snap).
        let b = |k: f32| rect(r.right() - 46.0 * k, r.top(), r.right() - 46.0 * (k - 1.0), r.top() + 32.0);
        let (min, max, close) = (b(3.0), b(2.0), b(1.0));
        let (rm, rc) = (ui.interact(min, Id::unique("win-min"), Sense::click()), ui.interact(close, Id::unique("win-close"), Sense::click()));
        rm.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Réduire"));
        rc.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Fermer"));
        if rm.hovered() {
            p.rect_filled(min, 0, t.btn(rm.is_pointer_button_down_on()));
        }
        if rc.hovered() {
            p.rect_filled(close, 0, Color32::from_rgb(0xC4, 0x2B, 0x1C));
        }
        if chrome::MAX_HOVER.load(Relaxed) {
            p.rect_filled(max, 0, t.btn(chrome::MAX_DOWN.load(Relaxed)));
        }
        let focused = ui.input(|i| i.focused);
        let c = if focused { t.text } else { t.off };
        let g = |r: Rect, s: &str, c: Color32| {
            p.text(r.center(), Align2::CENTER_CENTER, s, glyphs(10.0), c);
        };
        g(min, gl::MIN, c);
        g(max, if chrome::is_maximized() { gl::RESTORE } else { gl::MAX }, c);
        g(close, gl::CLOSE, if rc.hovered() { Color32::WHITE } else { c });
        if rm.clicked() {
            self.ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        if rc.clicked() {
            self.closing = true;
            self.ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        solid.extend([min, close]);
        let ppp = self.ctx.pixels_per_point();
        let px = |r: Rect| [(r.left() * ppp) as i32, (r.top() * ppp) as i32, (r.right() * ppp).ceil() as i32, (r.bottom() * ppp).ceil() as i32];
        // Un menu ouvert doit recevoir aussi les clics sur la barre de titre.
        if self.menu.is_some() {
            solid.push(r);
        }
        chrome::set_zones((r.bottom() * ppp) as i32, solid.into_iter().map(px).collect(), px(max));
        let title = self.title(&self.tab().loc);
        if self.ctx.input(|i| i.viewport().title.as_deref() != Some(&title)) {
            self.ctx.send_viewport_cmd(ViewportCommand::Title(title));
        }
    }

    /// Bouton plat ; dessine le survol et renvoie « clique ».
    fn flat(&mut self, ui: &Ui, r: Rect, name: &str, tip: &str, on: bool) -> bool {
        let resp = ui.interact(r, Id::unique(("flat", name)), if on { Sense::click() } else { Sense::hover() });
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, on, name));
        if on && resp.hovered() {
            ui.painter().rect_filled(r, 4, self.t.btn(resp.is_pointer_button_down_on()));
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r, 4, Stroke::new(1.5, self.t.text), StrokeKind::Inside);
        }
        let c = resp.clicked();
        if !tip.is_empty() {
            resp.on_hover_text(tip);
        }
        c
    }

    pub fn loc_icon(&mut self, p: &Painter, loc: &Loc, c: Pos2, size: f32) {
        let px = self.px(size);
        let tex = self.icons.path(&loc.icon_path(), px).or_else(|| if matches!(loc, Loc::Dir(_)) { self.icons.folder(px) } else { None });
        if let Some(t) = tex {
            image(p, &t, Rect::from_center_size(c, vec2(size, size)));
        }
    }

    fn nav_bar(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let p = ui.painter().clone();
        p.rect_filled(r, 0, t.bar);
        let cy = r.center().y;
        let tab = self.tab();
        let loading = matches!(tab.state, Load::Loading(_));
        let (at, hist, up) = (tab.at, tab.hist.len(), tab.loc.parent().is_some());
        let back = at > 0 || tab.search.is_some();
        let btns = [
            (gl::BACK, "Précédent", "Précédent (Alt + Gauche)", back, Act::Back),
            (gl::FORWARD, "Suivant", "Suivant (Alt + Droite)", at + 1 < hist, Act::Forward),
            (gl::UP, "Dossier parent", "Dossier parent (Alt + Haut)", up, Act::Up),
            (gl::REFRESH, "Actualiser", "Actualiser (F5)", true, Act::Refresh),
        ];
        for (i, (g, name, tip, on, act)) in btns.into_iter().enumerate() {
            let b = Rect::from_center_size(pos2(r.left() + 28.0 + 48.0 * i as f32, cy), vec2(40.0, 32.0));
            if self.flat(ui, b, name, tip, on) {
                self.acts.push(act);
            }
            p.text(b.center(), Align2::CENTER_CENTER, g, glyphs(13.0), if on { t.text } else { t.off });
            // Clic droit sur les fleches : historique.
            if i < 2 && ui.interact(b, Id::unique(("hist", i)), Sense::hover()).contains_pointer() && ui.input(|i| i.pointer.secondary_clicked()) {
                let v: Vec<_> = self.tab().hist.iter().enumerate().map(|(k, h)| item(self.title(&h.loc), None, Act::Hist(k)).dot(k == at)).rev().take(12).collect();
                self.menu = Some(Menu::new(b.left_bottom(), v));
            }
        }
        let sw = (r.width() * 0.231).clamp(120.0, 420.0);
        let addr = rect(r.left() + 202.0, cy - 16.0, r.right() - 11.0 - sw - 8.0, cy + 16.0);
        let search = rect(r.right() - 11.0 - sw, cy - 16.0, r.right() - 11.0, cy + 16.0);
        self.address(ui, addr, loading);
        self.search_box(ui, search);
    }

    fn address(&mut self, ui: &mut Ui, r: Rect, loading: bool) {
        let t = self.t;
        let p = ui.painter().with_clip_rect(r);
        let editing = self.tab().address.is_some();
        p.rect_filled(r, 4, if editing { t.field_edit } else { t.field });
        if !t.dark || editing {
            p.rect_stroke(r, 4, Stroke::new(1.0, t.line), StrokeKind::Inside);
        }
        if editing {
            let id = Id::unique("address-edit");
            let tab = self.tab_mut();
            let fresh = std::mem::take(&mut tab.address_new);
            let mut s = tab.address.take().unwrap_or_default();
            let resp = edit_line(ui, r.shrink2(vec2(10.0, 0.0)), id, &mut s, "", 13.0);
            p.hline(r.x_range(), r.bottom() - 1.0, Stroke::new(2.0, t.accent));
            if fresh {
                resp.request_focus();
                select_range(&self.ctx, id, 0, s.chars().count());
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                return;
            }
            if resp.lost_focus() && !fresh {
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.commit_address(s);
                }
                return;
            }
            self.tab_mut().address = Some(s);
            return;
        }
        let bg = ui.interact(r, Id::unique("address"), Sense::click());
        bg.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Barre d'adresses"));
        let loc = self.tab().loc.clone();
        let mut crumbs: Vec<(String, Loc)> = loc.crumbs(&self.known, |r| self.drive_name(r));
        for c in &mut crumbs {
            c.0 = self.title(&c.1);
        }
        if let Some(q) = &self.tab().search {
            crumbs.push((format!("Résultats de la recherche pour « {q} »"), loc));
        }
        let mut x = r.left() + 8.0;
        let pc = rect(x, r.top() + 3.0, x + 28.0, r.bottom() - 3.0);
        if self.flat(ui, pc, "Emplacements", "", true) {
            let v = [Loc::Home, Loc::Gallery, Loc::ThisPc, Loc::Network];
            let v = v.into_iter().chain(self.known.list.iter().map(|k| Loc::Dir(k.1.clone())));
            self.menu = Some(Menu::new(pc.left_bottom() + vec2(0.0, 6.0), v.map(|l| item(self.title(&l), None, Act::Go(l))).collect()));
        }
        p.text(pc.center(), Align2::CENTER_CENTER, gl::PC, glyphs(15.0), t.text);
        x += 32.0;
        let width = |s: &str| p.layout_no_wrap(s.into(), font(13.0), t.text).size().x + 16.0;
        let ws: Vec<f32> = crumbs.iter().map(|c| width(&c.0).min(260.0)).collect();
        // Trop long : on masque les premiers segments, comme Windows.
        let mut first = 0;
        while first + 1 < crumbs.len() && ws[first..].iter().map(|w| w + 20.0).sum::<f32>() + 60.0 > r.right() - x {
            first += 1;
        }
        let last = crumbs.len() - 1;
        for (i, (name, l)) in crumbs.iter().enumerate().skip(first) {
            let chev = rect(x, r.top() + 3.0, x + 20.0, r.bottom() - 3.0);
            // Le chevron ouvre le contenu de l'element a sa gauche.
            let parent = i.checked_sub(1).and_then(|k| crumbs.get(k)).map(|c| c.1.clone());
            let clicked = self.flat(ui, chev, &format!("Sous-dossiers {i}"), "", parent.is_some());
            p.text(chev.center(), Align2::CENTER_CENTER, gl::RIGHT, glyphs(9.0), t.text);
            if clicked && let Some(l) = parent {
                self.crumb_menu(l, chev.left_bottom() + vec2(0.0, 6.0));
            }
            x += 20.0;
            let b = rect(x, r.top() + 3.0, (x + ws[i]).min(r.right() - 30.0), r.bottom() - 3.0);
            let resp = ui.interact(b, Id::unique(("crumb", i)), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
            if resp.hovered() {
                p.rect_filled(b, 4, t.btn(resp.is_pointer_button_down_on()));
            }
            text(&p, b.shrink2(vec2(8.0, 0.0)), name, font(13.0), t.text, Align::Min);
            if resp.clicked() {
                self.acts.push(Act::Go(l.clone()));
            }
            if resp.clicked_by(PointerButton::Middle) {
                self.acts.push(Act::Tab(l.clone()));
            }
            if self.over(ui, b) {
                self.drop_target(l);
                p.rect_stroke(b, 4, Stroke::new(1.0, t.accent), StrokeKind::Inside);
            }
            x = b.right();
            if i == last && matches!(l, Loc::Dir(_) | Loc::ThisPc) && self.tab().search.is_none() {
                let chev = rect(x, r.top() + 3.0, x + 20.0, r.bottom() - 3.0);
                if self.flat(ui, chev, "Sous-dossiers du dossier courant", "", true) {
                    self.crumb_menu(l.clone(), chev.left_bottom() + vec2(0.0, 6.0));
                }
                p.text(chev.center(), Align2::CENTER_CENTER, gl::RIGHT, glyphs(9.0), t.text);
            }
        }
        if bg.clicked() {
            self.acts.push(Act::EditAddress);
        }
        if bg.secondary_clicked()
            && let Some(pos) = bg.interact_pointer_pos()
        {
            self.menu = Some(Menu::new(
                pos,
                vec![item("Copier l'adresse en tant que texte", Some(Ic::Copy), Act::CopyPath), item("Modifier l'adresse", Some(Ic::Rename), Act::EditAddress)],
            ));
        }
        // Lecture en cours : fine barre animee sous l'adresse.
        if loading && let Load::Loading(since) = self.tab().state && since.elapsed().as_millis() > 300 {
            let k = (ui.input(|i| i.time) * 0.7).fract() as f32;
            let w = r.width() * 0.3;
            let x = r.left() - w + k * (r.width() + w);
            p.hline(x..=x + w, r.bottom() - 1.0, Stroke::new(2.0, t.accent));
            self.ctx.request_repaint_after_secs(0.03);
        } else if loading {
            self.ctx.request_repaint_after_secs(0.3);
        }
    }

    fn search_box(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let p = ui.painter().clone();
        let id = Id::unique("search-edit");
        let focus = ui.memory(|m| m.has_focus(id));
        p.rect_filled(r, 4, if focus { t.field_edit } else { t.field });
        if !t.dark || focus {
            p.rect_stroke(r, 4, Stroke::new(1.0, t.line), StrokeKind::Inside);
        }
        let hint = format!("Rechercher dans : {}", self.title(&self.tab().loc));
        let mut s = std::mem::take(&mut self.tab_mut().search_text);
        let resp = edit_line(ui, rect(r.left() + 12.0, r.top(), r.right() - 38.0, r.bottom()), id, &mut s, &hint, 13.0);
        if focus {
            p.hline(r.shrink(2.0).x_range(), r.bottom() - 1.0, Stroke::new(2.0, t.accent));
        }
        if resp.changed() && self.set.instant && !self.tab().loc.dir().is_some_and(crate::shell::secure::is_remote) {
            self.search_due = Some(std::time::Instant::now() + std::time::Duration::from_millis(160));
            self.ctx.request_repaint_after_secs(0.17);
        }
        // Fleche bas : du champ vers le premier resultat.
        if focus && ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) && !self.tab().view.order.is_empty() {
            resp.surrender_focus();
            self.select_at(0, Modifiers::NONE);
        }
        if std::mem::take(&mut self.focus_search) {
            resp.request_focus();
            select_range(&self.ctx, id, 0, s.chars().count());
        }
        let active = !s.is_empty();
        let b = rect(r.right() - 36.0, r.top() + 3.0, r.right() - 4.0, r.bottom() - 3.0);
        self.tab_mut().search_text = s.clone();
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let esc = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
        if self.flat(ui, b, if active { "Effacer la recherche" } else { "Rechercher" }, "", true) {
            if active { self.end_search() } else { self.focus_search = true }
        } else if enter {
            if self.tab().search.as_ref() == Some(&s) { self.select_at(0, Modifiers::NONE) } else { self.start_search(s) }
        } else if esc {
            self.end_search();
        }
        p.text(b.center(), Align2::CENTER_CENTER, if active { gl::STOP } else { gl::SEARCH }, glyphs(12.0), t.text);
    }

    fn command_bar(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let p = ui.painter().clone();
        p.rect_filled(r, 0, if t.dark { t.content } else { t.bar });
        p.hline(r.x_range(), r.top(), Stroke::new(1.0, t.line));
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, t.line));
        let cy = r.center().y;
        let w = r.width();
        let (writable, any, modify) = (self.tab().dir().is_some(), !self.tab().sel.is_empty(), self.can_modify());
        let paste = writable && clipboard::has_files();
        let files = any && self.tab().selected().iter().all(|e| !e.is_dir);
        let below = |b: Rect| b.left_bottom() + vec2(0.0, 4.0);

        // Tres etroit : sans libelles, pour garder « Voir plus » a l'ecran.
        let tiny = w < 632.0;
        let step = if tiny { 40.0 } else { 48.0 };
        let mut x = r.left() + 7.0;
        let b = rect(x, cy - 19.0, x + if tiny { 56.0 } else { 110.0 }, cy + 19.0);
        if self.labeled(ui, b, Ic::New, if tiny { "" } else { "Nouveau" }, true, writable) {
            self.menu = Some(Menu::new(below(b), new_items()));
        }
        x = b.right() + 4.0;
        p.vline(x, cy - 16.0..=cy + 16.0, Stroke::new(1.0, t.line));
        x += 26.0;
        for (ic, name, tip, on, act) in [
            (Ic::Cut, "Couper", "Couper (Ctrl+X)", modify, Act::Cut),
            (Ic::Copy, "Copier", "Copier (Ctrl+C)", any, Act::Copy),
            (Ic::Paste, "Coller", "Coller (Ctrl+V)", paste, Act::Paste(None)),
            (Ic::Rename, "Renommer", "Renommer (F2)", modify, Act::Rename),
            (Ic::Share, "Partager", "Partager", files, Act::Share),
            (Ic::Delete, "Supprimer", "Supprimer (Suppr)", modify, Act::Delete),
        ] {
            let b = Rect::from_center_size(pos2(x, cy), vec2(40.0, 38.0));
            if self.flat(ui, b, name, tip, on) {
                self.acts.push(act);
            }
            icon(&p, b.center(), ic, &t, on);
            x += step;
        }
        x -= 22.0;
        p.vline(x, cy - 16.0..=cy + 16.0, Stroke::new(1.0, t.line));
        x += 8.0;
        let narrow = w < 820.0;
        let b = rect(x, cy - 19.0, x + if narrow { 48.0 } else { 80.0 }, cy + 19.0);
        if self.labeled(ui, b, Ic::Sort, if narrow { "" } else { "Trier" }, true, true) {
            self.menu = Some(Menu::new(below(b), self.sort_items()));
        }
        x = b.right() + 8.0;
        let b = rect(x, cy - 19.0, x + if narrow { 48.0 } else { 98.0 }, cy + 19.0);
        let ic = if self.tab().spec.mode == Mode::Details { Ic::View } else { mode_icon(self.tab().spec.mode) };
        if self.labeled(ui, b, ic, if narrow { "" } else { "Afficher" }, true, true) {
            self.menu = Some(Menu::new(below(b), self.view_items()));
        }
        x = b.right() + 4.0;
        p.vline(x, cy - 16.0..=cy + 16.0, Stroke::new(1.0, t.line));
        let sel = self.tab().selected();
        let zip = sel.len() == 1 && is_archive(sel[0]);
        if zip && w > 930.0 {
            let b = rect(x + 6.0, cy - 19.0, x + 118.0, cy + 19.0);
            if self.labeled(ui, b, Ic::G(gl::ZIP), "Extraire tout", false, true) {
                self.acts.push(Act::Unzip);
            }
            x = b.right();
        }
        let b = rect(x + 6.0, cy - 19.0, x + 46.0, cy + 19.0);
        if self.flat(ui, b, "Voir plus", "Voir plus", true) {
            let has = !self.tab().view.order.is_empty();
            let pin = self.tab().dir();
            let mut v = vec![
                item("Annuler", Some(Ic::G(gl::UNDO)), Act::Undo).keys("Ctrl+Z").on(self.can_undo()),
                sep(),
                item("Compresser dans un fichier ZIP", Some(Ic::G(gl::ZIP)), Act::Zip).on(modify && writable),
                item("Copier en tant que chemin d'accès", Some(Ic::G(gl::LINK)), Act::CopyPath).on(any || writable),
                item("Propriétés", Some(Ic::G(gl::PROPS)), Act::Props).keys("Alt+Entrée"),
                sep(),
                item("Sélectionner tout", Some(Ic::G(gl::SELECT_ALL)), Act::All).keys("Ctrl+A").on(has),
                item("Ne rien sélectionner", None, Act::NoSel).on(any),
                item("Inverser la sélection", None, Act::Invert).on(has),
            ];
            if let Some(d) = pin {
                v.extend([sep(), item("Épingler à Accès rapide", Some(Ic::G(gl::PIN_LINE)), Act::Verb(d, "pintohome"))]);
            }
            v.extend([sep(), item("Paramètres", Some(Ic::G(gl::GEAR)), Act::Settings).keys("Ctrl+,")]);
            self.menu = Some(Menu::new(below(b), v));
        }
        p.text(b.center(), Align2::CENTER_CENTER, gl::MORE, glyphs(15.0), t.text);
        // Trop etroit : « Voir plus » contient aussi les parametres.
        let details = w > 731.0;
        if w > 632.0 {
            let x = r.right() - if details { 146.0 } else { 52.0 };
            let b = rect(x, cy - 19.0, x + 40.0, cy + 19.0);
            if self.options {
                p.rect_filled(b, 4, t.btn(false));
            }
            if self.flat(ui, b, "Paramètres", "Paramètres (Ctrl+,)", true) {
                self.acts.push(Act::Settings);
            }
            p.text(b.center(), Align2::CENTER_CENTER, gl::GEAR, glyphs(15.0), t.text);
        }
        if details {
            let b = rect(r.right() - 98.0, cy - 19.0, r.right() - 12.0, cy + 19.0);
            if self.set.pane != Pane::None {
                p.rect_filled(b, 4, t.btn(false));
            }
            if self.labeled(ui, b, Ic::Pane, "Détails", false, true) {
                self.acts.push(Act::TogglePane(if self.set.pane == Pane::None { Pane::Details } else { self.set.pane }));
            }
        }
    }

    fn labeled(&mut self, ui: &Ui, b: Rect, ic: Ic, s: &str, arrow: bool, on: bool) -> bool {
        let t = self.t;
        let name = if s.is_empty() { format!("{ic:?}") } else { s.to_string() };
        let c = self.flat(ui, b, &name, "", on);
        let p = ui.painter();
        let col = if on { t.text } else { t.off };
        icon(p, pos2(b.left() + 20.0, b.center().y), ic, &t, on);
        text(p, rect(b.left() + 36.0, b.top(), b.right(), b.bottom()), s, font(12.0), col, Align::Min);
        if arrow {
            p.text(pos2(b.right() - 11.0, b.center().y), Align2::CENTER_CENTER, gl::DOWN, glyphs(8.0), col);
        }
        c
    }

    pub fn sort_items(&self) -> Vec<Item> {
        let s = self.tab().spec;
        let k = |n: &str, k: Key| item(n, None, Act::Sort(k)).dot(s.sort == k);
        let g = |n: &str, k: Key| item(n, None, Act::Group(k)).dot(s.group == k);
        vec![
            k("Nom", Key::Name),
            k("Modifié le", Key::Modified),
            k("Type", Key::Type),
            k("Taille", Key::Size),
            k("Date de création", Key::Created),
            sep(),
            item("Croissant", None, Act::Desc(false)).dot(!s.desc),
            item("Décroissant", None, Act::Desc(true)).dot(s.desc),
            sep(),
            sub(
                "Regrouper par",
                None,
                vec![
                    g("Nom", Key::Name),
                    g("Modifié le", Key::Modified),
                    g("Type", Key::Type),
                    g("Taille", Key::Size),
                    g("Date de création", Key::Created),
                    sep(),
                    g("(Aucun)", Key::None),
                ],
            ),
        ]
    }

    pub fn view_items(&self) -> Vec<Item> {
        let mode = self.tab().spec.mode;
        let m = |n: &str, k: &'static str, v: Mode| item(n, Some(mode_icon(v)), Act::View(v)).keys(k).dot(mode == v);
        vec![
            m("Très grandes icônes", "Ctrl+Maj+1", Mode::Huge),
            m("Grandes icônes", "Ctrl+Maj+2", Mode::Large),
            m("Icônes moyennes", "Ctrl+Maj+3", Mode::Medium),
            m("Petites icônes", "Ctrl+Maj+4", Mode::Small),
            m("Liste", "Ctrl+Maj+5", Mode::List),
            m("Détails", "Ctrl+Maj+6", Mode::Details),
            m("Mosaïques", "Ctrl+Maj+7", Mode::Tiles),
            m("Contenu", "Ctrl+Maj+8", Mode::Content),
            sep(),
            item("Volet Détails", Some(Ic::Pane), Act::TogglePane(Pane::Details)).check(self.set.pane == Pane::Details),
            item("Volet de visualisation", Some(Ic::Pane), Act::TogglePane(Pane::Preview)).keys("Alt+P").check(self.set.pane == Pane::Preview),
            item("Double volet", Some(Ic::Dual), Act::Set(Opt::Dual)).keys("Ctrl+Maj+D").check(self.set.dual),
            sep(),
            sub(
                "Afficher",
                None,
                vec![
                    item("Volet de navigation", None, Act::NavPane).check(self.set.nav_pane),
                    item("Affichage compact", None, Act::Compact).check(self.set.compact),
                    item("Cases à cocher des éléments", None, Act::Checkboxes).check(self.set.checkboxes),
                    item("Extensions de noms de fichiers", None, Act::Ext).check(self.set.show_ext),
                    item("Éléments masqués", None, Act::Hidden).check(self.set.show_hidden),
                ],
            ),
        ]
    }

    fn status_bar(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let p = ui.painter().clone();
        p.rect_filled(r, 0, t.status);
        let tab = self.tab();
        let n = tab.view.order.len();
        let mut parts = vec![if n == 1 { "1 élément".to_string() } else { format!("{n} élément(s)") }];
        let sel = tab.sel.len();
        if sel > 0 {
            let s = if sel == 1 { "1 élément sélectionné".to_string() } else { format!("{sel} éléments sélectionnés") };
            // Total affiche seulement si la selection ne contient que des fichiers.
            let mut size = Some(0u64);
            for i in &tab.sel {
                size = match (size, tab.entry(*i)) {
                    (Some(s), Some(e)) if !e.is_dir => s.checked_add(e.size),
                    _ => None,
                };
            }
            parts.push(size.map_or(s.clone(), |z| format!("{s}  {}", size_short(z))));
        }
        if tab.search.is_some() && matches!(tab.state, Load::Loading(_)) {
            parts.push("Recherche en cours…".into());
        }
        let mut x = r.left() + 14.0;
        for s in parts {
            x += text(&p, rect(x, r.top(), r.right() - 80.0, r.bottom()), &s, font(12.0), t.text, Align::Min) + 10.0;
            p.vline(x, r.center().y - 6.0..=r.center().y + 6.0, Stroke::new(1.0, t.text));
            x += 10.0;
        }
        for (i, (mode, name)) in [(Mode::Large, "Afficher les éléments avec de grandes miniatures"), (Mode::Details, "Afficher des informations sur chaque élément")].into_iter().enumerate() {
            let b = Rect::from_center_size(pos2(r.right() - 17.0 - 25.0 * i as f32, r.center().y), vec2(24.0, 24.0));
            let on = self.tab().spec.mode == mode;
            if on {
                p.rect(b, 0, t.btn(false), Stroke::new(1.0, t.sep), StrokeKind::Inside);
            }
            if self.flat(ui, b, name, name, true) {
                self.acts.push(Act::View(mode));
            }
            let c = b.center();
            let q = Rect::from_center_size(c, vec2(14.0, 14.0));
            p.rect_filled(q, 1, t.text2);
            let ink = if t.dark { Color32::BLACK } else { Color32::WHITE };
            if mode == Mode::Details {
                for k in 0..4 {
                    p.hline(q.left() + 2.0..=q.right() - 2.0, q.top() + 2.5 + 3.0 * k as f32, Stroke::new(1.0, ink));
                }
            } else {
                p.rect_stroke(q.shrink(2.0), 0, Stroke::new(1.0, ink), StrokeKind::Inside);
            }
        }
    }

    fn overlays(&mut self, ui: &mut Ui, full: Rect, body: Rect) {
        let t = self.t;
        let now = ui.input(|i| i.time);
        self.toasts.retain(|x| x.until > now);
        let p = self.ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("toasts")));
        let mut y = body.bottom() - 12.0;
        for x in self.toasts.iter().rev() {
            let g = elided(&p, &x.text, font(12.5), t.text, 420.0, 3);
            let size = g.size() + vec2(56.0, 24.0);
            let r = Rect::from_min_size(pos2(body.right() - size.x - 14.0, y - size.y), size);
            p.add(epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(90) }.as_shape(r, 6));
            p.rect(r, 6, t.menu, Stroke::new(1.0, t.menu_line), StrokeKind::Inside);
            p.text(pos2(r.left() + 20.0, r.center().y), Align2::CENTER_CENTER, gl::INFO, glyphs(15.0), t.icon_accent);
            p.galley(pos2(r.left() + 40.0, r.top() + 12.0), g, t.text);
            y -= size.y + 8.0;
        }
        if !self.toasts.is_empty() {
            self.ctx.request_repaint_after_secs(0.5);
        }
        // Fichiers venant d'une autre application.
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        if hovering {
            p.rect_stroke(body.shrink(2.0), 4, Stroke::new(2.0, t.accent), StrokeKind::Inside);
        }
        let dropped: Vec<std::path::PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            match self.tab().dir() {
                Some(dest) => {
                    let copy = drop_copies(&dropped, &dest, ui.input(|i| i.modifiers));
                    self.acts.push(Act::Drop { paths: dropped, dest, copy });
                }
                None => self.toast("Impossible de déposer des fichiers ici."),
            }
        }
        if let Some(d) = &self.drag
            && let Some(m) = ui.input(|i| i.pointer.latest_pos())
        {
            let p = self.ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("ghost")));
            let s = match &d.target {
                Some((dest, name)) => {
                    let copy = drop_copies(&d.paths, dest, ui.input(|i| i.modifiers));
                    format!("{} vers {name}", if copy { "Copier" } else { "Déplacer" })
                }
                None => d.label.clone(),
            };
            let g = elided(&p, &s, font(12.0), t.text, 280.0, 1);
            let r = Rect::from_min_size(m + vec2(14.0, 14.0), g.size() + vec2(16.0, 10.0));
            let r = r.translate(vec2((full.right() - r.right()).min(0.0), (full.bottom() - r.bottom()).min(0.0)));
            p.rect(r, 4, t.menu, Stroke::new(1.0, t.menu_line), StrokeKind::Inside);
            p.galley(r.min + vec2(8.0, 5.0), g, t.text);
            self.ctx.request_repaint();
        }
    }

    /// Le pointeur porte-t-il des fichiers au-dessus de `r` ?
    pub fn over(&self, ui: &Ui, r: Rect) -> bool {
        self.drag.is_some() && ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| r.contains(p))
    }

    pub fn drop_target(&mut self, loc: &Loc) {
        let name = self.title(loc);
        if let (Some(d), Loc::Dir(p)) = (&mut self.drag, loc)
            && !d.paths.contains(p)
        {
            d.target = Some((p.clone(), name));
        }
    }
}

pub fn new_items() -> Vec<Item> {
    vec![
        item("Dossier", Some(Ic::G(gl::FOLDER)), Act::NewFolder).keys("Ctrl+Maj+N"),
        sep(),
        item("Document texte", Some(Ic::G(gl::DOC)), Act::NewText),
    ]
}

pub fn mode_icon(m: Mode) -> Ic {
    match m {
        Mode::Huge | Mode::Large => Ic::G(gl::PICTURE),
        Mode::Medium | Mode::Small => Ic::G(gl::GRID),
        Mode::List => Ic::G(gl::LIST),
        Mode::Details => Ic::View,
        Mode::Tiles => Ic::G(gl::TILES),
        Mode::Content => Ic::G(gl::GROUP),
    }
}

pub fn is_archive(e: &crate::fs::Entry) -> bool {
    ["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz"].contains(&e.ext().to_lowercase().as_str())
}

/// Image calee sur les pixels, pour des icones nettes.
pub fn image(p: &Painter, t: &TextureHandle, r: Rect) {
    image_tint(p, t, r, Color32::WHITE);
}
pub fn image_tint(p: &Painter, t: &TextureHandle, r: Rect, tint: Color32) {
    let ppp = p.pixels_per_point();
    let s = |v: f32| (v * ppp).round() / ppp;
    // Centre en conservant les proportions.
    let ts = t.resolution_vec2();
    let k = (r.width() / ts.x).min(r.height() / ts.y);
    let size = ts * k;
    let min = r.center() - size / 2.0;
    let q = Rect::from_min_size(pos2(s(min.x), s(min.y)), size);
    p.image(t.id(), q, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
}

pub fn splitter(ui: &Ui, name: &str, x: f32, y: Rangef) -> Option<f32> {
    let r = Rect::from_x_y_ranges(x - 3.0..=x + 3.0, y);
    let resp = ui.interact(r, Id::unique(name), Sense::drag()).on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
    if resp.dragged() { resp.interact_pointer_pos().map(|p| p.x) } else { None }
}

/// Champ de saisie sans cadre, centre verticalement dans `r`.
pub fn edit_line(ui: &mut Ui, r: Rect, id: Id, s: &mut String, hint: &str, size: f32) -> Response {
    let mut c = ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)).id_salt(id));
    c.set_clip_rect(r.expand(1.0));
    let color = c.visuals().override_text_color.unwrap_or(Color32::GRAY).gamma_multiply(0.7);
    let e = TextEdit::singleline(s)
        .id(id)
        .frame(egui::Frame::NONE)
        .margin(Margin::ZERO)
        .font(font(size))
        .desired_width(r.width())
        .hint_text(RichText::new(hint).font(font(size)).color(color));
    let o = c.add(e);
    // Toute la hauteur du champ est cliquable, pas seulement la ligne de texte.
    if ui.interact(r, id.with("zone"), Sense::click()).on_hover_cursor(CursorIcon::Text).clicked() && !o.has_focus() {
        o.request_focus();
    }
    o
}

pub fn select_range(ctx: &egui::Context, id: Id, from: usize, to: usize) {
    let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
    use egui::text::{CCursor, CCursorRange};
    st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))));
    TextEdit::store_state(ctx, id, st);
}
