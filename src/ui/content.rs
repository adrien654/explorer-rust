//! Zone centrale : liste des fichiers dans tous les modes d'affichage.
use super::bars::{edit_line, is_archive, new_items, select_range, splitter};
use super::layout::{Layout, *};
use super::menu::*;
use super::theme::*;
use crate::app::*;
use crate::fs::{Key, *};
use crate::loc::Loc;
use crate::shell::clipboard;
use crate::shell::util::format_date;
use eframe::egui::{self, *};
use std::collections::HashSet;

const HEADER: f32 = 27.0;

impl App {
    fn columns(&self) -> Vec<(usize, &'static str, f32, Key)> {
        let c = self.set.columns;
        let mut v = vec![(0, "Nom", c[0], Key::Name), (1, "Modifié le", c[1], Key::Modified), (2, "Type", c[2], Key::Type), (3, "Taille", c[3], Key::Size)];
        if self.tab().search.is_some() {
            v.push((4, "Dossier", c[4], Key::None));
        }
        v
    }

    /// Rectangle a l'ecran d'un element, d'apres la derniere mise en page.
    pub fn item_rect(&self, id: u32) -> Option<Rect> {
        let t = self.tab();
        let r = t.layout.rect(t.order_pos(id)?, t.scroll)?;
        Some(r.translate(t.area.min.to_vec2()))
    }

    pub fn content(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let mut area = r;
        let details = self.tab().spec.mode == Mode::Details && !matches!(self.tab().loc, Loc::Home);
        let cols = self.columns();
        let details_w: f32 = cols.iter().map(|c| c.2).sum();
        if details {
            area.min.y += HEADER;
        }
        // Mise en page.
        let home = self.tab().loc == Loc::Home && self.tab().search.is_none();
        let mode = self.tab().spec.mode;
        let compact = self.set.compact;
        let tab = self.tab_mut();
        let view = tab.view.clone();
        let prm = Params { n: view.order.len(), groups: &view.groups, collapsed: &tab.collapsed, area: area.size(), compact, details_w };
        // Accueil : dossiers en mosaique, fichiers recents en lignes.
        let sections = view.groups.clone();
        let layout = Layout::new(&prm, |i| match sections.get(i) {
            Some(g) if home => if g.title == "Récent" { Mode::Content } else { Mode::Tiles },
            _ => mode,
        });
        tab.layout = layout.clone();
        tab.area = area;

        // Amener un element a l'ecran.
        let mut force = tab.scroll_to.take();
        if let Some(id) = tab.reveal.take()
            && let Some(b) = tab.order_pos(id).and_then(|i| layout.rect(i, Vec2::ZERO))
        {
            let mut s = force.unwrap_or(tab.scroll);
            if b.top() < s.y + 2.0 {
                s.y = b.top() - 4.0;
            } else if b.bottom() > s.y + area.height() - 4.0 {
                s.y = b.bottom() - area.height() + 6.0;
            }
            if mode == Mode::List {
                s.x = s.x.clamp((b.right() - area.width() + 8.0).min(b.left() - 8.0), b.left().max(0.0));
            }
            s = s.max(Vec2::ZERO);
            if s != tab.scroll {
                force = Some(s);
            }
        }

        let bg = ui.interact(area, Id::unique(("content", self.tab().id)), Sense::click_and_drag());
        let band_scroll = self.rubber_band(ui, &bg, area, &layout);
        let force = band_scroll.or(force);

        let mut c = ui.new_child(UiBuilder::new().max_rect(area).id_salt(("files", self.tab().id)));
        c.set_clip_rect(area);
        let mut sa = ScrollArea::both().id_salt("scroll").auto_shrink(false).animated(false);
        if let Some(f) = force {
            sa = sa.scroll_offset(f);
        }
        let out = sa.show_viewport(&mut c, |ui, vp| {
            ui.set_min_size(layout.size);
            for g in &layout.blocks {
                self.group_head(ui, g, area, vp);
            }
            let mut vis = layout.hit(vp.expand(8.0));
            // Dernier demande = premier servi : l'ordre inverse charge le haut d'abord.
            vis.reverse();
            for i in vis {
                if let Some(b) = layout.rect(i, vp.min.to_vec2()) {
                    self.item(ui, i, b.translate(area.min.to_vec2()), &cols, layout.mode_of(i), home);
                }
            }
        });
        self.tab_mut().scroll = out.state.clamped_offset();

        // Ctrl + molette : changer la taille d'affichage.
        if bg.contains_pointer() || ui.rect_contains_pointer(area) {
            let z = ui.input(|i| i.zoom_delta());
            const S: [Mode; 8] = [Mode::Content, Mode::Tiles, Mode::Details, Mode::List, Mode::Small, Mode::Medium, Mode::Large, Mode::Huge];
            if z != 1.0 && !home {
                let k = S.iter().position(|m| *m == mode).unwrap_or(2);
                let k = if z > 1.0 { (k + 1).min(7) } else { k.saturating_sub(1) };
                self.acts.push(Act::View(S[k]));
            }
        }

        if let Some(b) = &self.tab().band
            && let Some(m) = ui.input(|i| i.pointer.latest_pos())
        {
            let o = area.min.to_vec2() - self.tab().scroll;
            let q = Rect::from_two_pos(b.0 + o, m).intersect(area);
            ui.painter().rect(q, 0, t.accent.gamma_multiply(0.3), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        if details {
            self.header(ui, Rect::from_min_max(r.min, pos2(r.right(), r.top() + HEADER)), &cols);
        }

        // Depot dans le dossier courant si aucun dossier n'est vise.
        if self.over(ui, area) && self.drag.as_ref().is_some_and(|d| d.target.is_none()) {
            let l = self.tab().loc.clone();
            // Deja dans ce dossier : seul Ctrl (dupliquer) a un sens.
            let here = self.drag.as_ref().zip(l.dir()).is_some_and(|(d, l)| d.paths.iter().all(|p| p.parent() == Some(l)));
            if self.tab().search.is_none() && (!here || ui.input(|i| i.modifiers.ctrl)) {
                self.drop_target(&l);
            }
        }

        let ppos = bg.interact_pointer_pos();
        if bg.clicked() {
            let m = ui.input(|i| i.modifiers);
            if self.tab().rename.is_none() && !m.ctrl && !m.shift {
                self.tab_mut().sel.clear();
            }
        }
        if bg.secondary_clicked()
            && let Some(p) = ppos
        {
            self.tab_mut().sel.clear();
            self.context_menu(p);
        }

        self.message(ui, area);
    }

    fn message(&mut self, ui: &Ui, area: Rect) {
        let t = self.t;
        let tab = self.tab();
        let p = ui.painter().with_clip_rect(area);
        let top = pos2(area.center().x, area.top() + 24.0);
        match &tab.state {
            Load::Failed(m) => {
                p.text(pos2(area.center().x, area.top() + 60.0), Align2::CENTER_CENTER, gl::WARN, glyphs(32.0), t.text2);
                let g = p.layout(m.clone(), font(13.0), t.text, (area.width() - 60.0).max(80.0));
                p.galley(pos2(area.center().x - g.size().x / 2.0, area.top() + 92.0), g, t.text);
            }
            Load::Loading(s) if tab.view.order.is_empty() => {
                if s.elapsed().as_millis() > 400 {
                    p.text(top, Align2::CENTER_CENTER, if tab.search.is_some() { "Recherche en cours…" } else { "Chargement…" }, font(12.0), t.text);
                }
            }
            Load::Ready if tab.view.order.is_empty() => {
                let s = match (&tab.search, &tab.loc) {
                    (Some(_), _) => "Aucun élément ne correspond à votre recherche.",
                    (_, Loc::Network) => "Aucun ordinateur visible sur le réseau.",
                    (_, Loc::Gallery) => "Aucune photo ni vidéo à afficher.",
                    _ => "Le dossier est vide.",
                };
                p.text(top, Align2::CENTER_CENTER, s, font(12.0), t.text);
            }
            _ => {}
        }
    }

    fn header(&mut self, ui: &mut Ui, r: Rect, cols: &[(usize, &'static str, f32, Key)]) {
        let t = self.t;
        let p = ui.painter().with_clip_rect(r);
        p.rect_filled(r, 0, t.content);
        let spec = self.tab().spec;
        let mut x = r.left() + PAD_X - self.tab().scroll.x;
        for (i, name, w, key) in cols {
            let b = Rect::from_min_max(pos2(x, r.top()), pos2(x + w, r.bottom()));
            let resp = ui.interact(b.intersect(r).shrink2(vec2(3.0, 0.0)), Id::unique(("col", self.tab().id, *i)), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::ColumnHeader, true, name));
            if resp.hovered() {
                p.rect_filled(b.with_max_y(b.bottom() - 1.0), 0, t.hover);
            }
            text(&p, b.with_min_x(x + if *i == 0 { 14.0 } else { 7.0 }).with_max_x(x + w - 6.0), name, font(12.0), t.text2, Align::Min);
            if spec.sort == *key {
                p.text(pos2(b.center().x, r.top() + 3.5), Align2::CENTER_CENTER, if spec.desc { gl::DOWN } else { gl::CHEVRON_UP }, glyphs(7.0), t.text2);
            }
            p.vline(x + w, r.top()..=r.bottom() - 1.0, Stroke::new(1.0, t.sep));
            if resp.clicked() && *key != Key::None {
                self.acts.push(if spec.sort == *key { Act::Desc(!spec.desc) } else { Act::Sort(*key) });
            }
            if resp.secondary_clicked()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                self.menu = Some(Menu::new(pos, self.sort_items()));
            }
            if let Some(nx) = splitter(ui, &format!("col-split-{}-{i}", self.tab().id), (x + w).min(r.right() + 50.0), r.y_range()).filter(|_| x + w < r.right() + 4.0) {
                self.set.columns[*i] = (nx - x).clamp(40.0, 2000.0);
            }
            x += w;
        }
    }

    fn group_head(&mut self, ui: &mut Ui, g: &Block, area: Rect, vp: Rect) {
        let Some(title) = &g.title else { return };
        let y = (g.y - vp.top() as f64) as f32 + area.top();
        if y + HEAD < area.top() || y > area.bottom() {
            return;
        }
        let t = self.t;
        let r = Rect::from_min_size(pos2(area.left() + 6.0, y), vec2(area.width() - 24.0, HEAD - 4.0));
        let resp = ui.interact(r, Id::unique(("group", self.tab().id, title)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, title));
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(r, 4, t.hover);
        }
        p.text(pos2(r.left() + 8.0, r.center().y), Align2::CENTER_CENTER, if g.collapsed { gl::RIGHT } else { gl::DOWN }, glyphs(8.0), t.text2);
        let s = if matches!(self.tab().loc, Loc::Home | Loc::ThisPc) { title.clone() } else { {
            // Le contenu des dossiers deplies ne compte pas dans le groupe.
            let (tab, all) = (self.tab(), g.end - g.start);
            let n = if tab.open.is_empty() { all } else { tab.view.order[g.start..g.end].iter().filter(|i| tab.entry(**i).is_some_and(|e| e.parent.is_none())).count() };
            format!("{title} ({n})")
        } };
        text(p, r.with_min_x(r.left() + 20.0), &s, font(12.0), t.text, Align::Min);
        if resp.clicked() {
            let c = &mut self.tab_mut().collapsed;
            if !c.remove(title) {
                c.insert(title.clone());
            }
        }
    }

    fn item(&mut self, ui: &mut Ui, i: usize, b: Rect, cols: &[(usize, &'static str, f32, Key)], mode: Mode, home: bool) {
        let t = self.t;
        let tab = self.tab();
        let Some(&id) = tab.view.order.get(i) else { return };
        let entries = tab.entries.clone();
        let Some(e) = entries.get(id as usize) else { return };
        let sel = tab.sel.contains(&id);
        let focus = tab.focus == Some(id);
        let renaming = tab.rename.as_ref().is_some_and(|r| r.id == id);
        let b = if mode == Mode::Details { b.with_max_x(b.right() - 3.0) } else { b };
        let resp = ui.interact(b, Id::unique(("file", tab.id, id)), Sense::click_and_drag());
        let label = self.label(e).to_string();
        resp.widget_info(|| WidgetInfo::selected(Role::ListItem, true, sel, &label));
        let over = e.is_dir && self.over(ui, b) && !sel;
        if over {
            self.drop_target(&Loc::Dir(e.path.clone()));
        }
        let p = ui.painter().clone();
        let hot = resp.hovered() && self.tab().band.is_none();
        if sel || hot || over {
            p.rect_filled(b, 4, if sel && hot { t.sel_hover } else if sel { t.sel } else { t.hover });
        }
        if focus && ui.input(|i| i.focused) && self.tab().sel.len() != 1 {
            p.rect_stroke(b, 4, Stroke::new(1.0, t.off), StrokeKind::Inside);
        }
        let dim = e.attrs & A_HIDDEN != 0 || self.set.hide_dots && e.is_dot() || self.cut.contains(&e.path);
        let tint = if dim { Color32::from_white_alpha(130) } else { Color32::WHITE };
        let fg = if dim { t.text.gamma_multiply(0.6) } else { t.text };
        let mut name_r;
        let mut align = Align::Min;
        match mode {
            Mode::Details => {
                let tree = self.set.tree && self.tab().search.is_none() && self.tab().loc.dir().is_some();
                let box_w = if self.set.checkboxes { 18.0 } else { 0.0 };
                let step = if tree { (e.depth as f32 * 16.0).min(cols[0].2 * 0.5) } else { 0.0 };
                if tree && e.is_dir {
                    let open = self.tab().open.contains(&e.path);
                    let cr = Rect::from_center_size(pos2(b.left() + 9.0 + box_w + step, b.center().y), vec2(18.0, b.height()));
                    let rc = ui.interact(cr, Id::unique(("fold", self.tab().id, id)), Sense::click());
                    rc.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {label}", if open { "Réduire" } else { "Développer" })));
                    let c = if rc.hovered() { t.icon_accent } else { t.text2 };
                    p.with_clip_rect(p.clip_rect().intersect(b)).text(cr.center(), Align2::CENTER_CENTER, if open { gl::DOWN } else { gl::RIGHT }, glyphs(8.0), c);
                    if rc.clicked() {
                        self.acts.push(Act::Expand(e.path.clone()));
                    }
                }
                let ck = box_w + step + if tree { 15.0 } else { 0.0 };
                self.entry_icon(&p, e, Rect::from_center_size(pos2(b.left() + 12.0 + ck, b.center().y), Vec2::splat(16.0)), false, tint);
                name_r = Rect::from_min_max(pos2(b.left() + 24.0 + ck, b.top()), pos2(b.left() + cols[0].2 - 8.0, b.bottom()));
                if !renaming {
                    text(&p, name_r, &label, font(12.0), fg, Align::Min);
                }
                let mut x = b.left() + cols[0].2;
                for (k, _, w, _) in &cols[1..] {
                    let c = Rect::from_min_max(pos2(x + 7.0, b.top()), pos2(x + w - 7.0, b.bottom()));
                    let (s, al) = match k {
                        1 => (format_date(e.modified), Align::Min),
                        2 => (self.icons.type_name(e), Align::Min),
                        3 if !e.is_dir => (size_kb(e.size), Align::Max),
                        3 if self.set.folder_sizes && e.drive.is_none() && e.attrs & A_REPARSE == 0 => match self.sizes.get(&e.path) {
                            Some((n, true)) => (size_kb(n), Align::Max),
                            // Total partiel, signale comme tel.
                            Some((n, false)) => (format!("{}…", size_kb(n)), Align::Max),
                            None => (String::new(), Align::Max),
                        },
                        4 => (e.path.parent().map(|p| p.display().to_string()).unwrap_or_default(), Align::Min),
                        _ => (String::new(), Align::Min),
                    };
                    text(&p, c, &s, font(12.0), if dim { t.off } else { t.text2 }, al);
                    x += w;
                }
            }
            Mode::Small | Mode::List => {
                self.entry_icon(&p, e, Rect::from_center_size(pos2(b.left() + 14.0, b.center().y), Vec2::splat(16.0)), false, tint);
                name_r = Rect::from_min_max(pos2(b.left() + 27.0, b.top()), pos2(b.right() - 6.0, b.bottom()));
                if !renaming {
                    text(&p, name_r, &label, font(12.0), fg, Align::Min);
                }
            }
            Mode::Tiles | Mode::Content => {
                let s = if mode == Mode::Tiles { 48.0 } else { 32.0 };
                self.entry_icon(&p, e, Rect::from_center_size(pos2(b.left() + 8.0 + s / 2.0, b.center().y), Vec2::splat(s)), e.section != 1, tint);
                let x = b.left() + s + 16.0;
                let wide = mode == Mode::Content && b.width() > 560.0;
                let right = if wide { b.left() + b.width() * 0.6 } else { b.right() - 8.0 };
                let row = |k: f32| Rect::from_min_max(pos2(x, b.center().y - 26.0 + 17.0 * k), pos2(right, b.center().y - 9.0 + 17.0 * k));
                let second = match (e.drive, home, e.section) {
                    (Some(_), ..) => String::new(),
                    (_, true, _) => e.path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
                    _ => self.icons.type_name(e),
                };
                let third = if e.is_dir || home { String::new() } else { size_short(e.size) };
                if let Some((total, free)) = e.drive.filter(|d| d.0 > 0) {
                    name_r = row(0.0);
                    let bar = Rect::from_min_size(pos2(x, b.center().y - 7.0), vec2(right - x, 14.0));
                    p.rect_filled(bar, 0, t.track);
                    let used = 1.0 - (free as f64 / total as f64).clamp(0.0, 1.0) as f32;
                    // Rouge sous 10 % d'espace libre, comme Windows.
                    let col = if used > 0.9 { Color32::from_rgb(0xDA, 0x26, 0x26) } else { t.accent };
                    p.rect_filled(bar.with_max_x(bar.left() + bar.width() * used), 0, col);
                    text(&p, row(2.1), &format!("{} libres sur {}", size_short(free), size_short(total)), font(12.0), t.text2, Align::Min);
                } else {
                    let k = if third.is_empty() { 0.55 } else { 0.05 };
                    name_r = if second.is_empty() { row(1.05) } else { row(k) };
                    text(&p, row(k + 1.0), &second, font(12.0), t.text2, Align::Min);
                    text(&p, row(k + 2.0), &third, font(12.0), t.text2, Align::Min);
                }
                if !renaming {
                    text(&p, name_r, &label, font(12.0), fg, Align::Min);
                }
                if wide {
                    let c = Rect::from_min_max(pos2(right + 12.0, b.top()), pos2(b.right() - 12.0, b.bottom()));
                    text(&p, c, &format_date(e.modified), font(12.0), t.text2, Align::Min);
                }
                if home && e.section == 1 && self.quick.iter().any(|q| q.pinned && q.path == e.path.to_string_lossy()) {
                    p.text(pos2(b.right() - 14.0, b.top() + 14.0), Align2::CENTER_CENTER, gl::PIN, glyphs(11.0), t.text2);
                }
            }
            Mode::Huge | Mode::Large | Mode::Medium => {
                let s = match mode {
                    Mode::Huge => 256.0,
                    Mode::Large => 96.0,
                    _ => 48.0,
                };
                self.entry_icon(&p, e, Rect::from_center_size(pos2(b.center().x, b.top() + 6.0 + s / 2.0), Vec2::splat(s)), true, tint);
                name_r = Rect::from_min_max(pos2(b.left() + 4.0, b.top() + s + 9.0), pos2(b.right() - 4.0, b.bottom() - 2.0));
                align = Align::Center;
                if !renaming {
                    let mut g = elided(&p, &label, font(12.0), fg, name_r.width(), 2);
                    if g.rows.is_empty() {
                        g = elided(&p, " ", font(12.0), fg, name_r.width(), 1);
                    }
                    p.galley(pos2(name_r.center().x - g.size().x / 2.0, name_r.top()), g, fg);
                }
            }
        }
        if e.attrs & A_REPARSE != 0 && e.is_dir && mode == Mode::Details {
            p.text(pos2(b.left() + 7.0, b.bottom() - 6.0), Align2::CENTER_CENTER, gl::LINK, glyphs(7.0), t.icon_accent);
        }
        if self.set.checkboxes && (sel || hot) {
            let c = if mode == Mode::Details { pos2(b.left() + 10.0, b.center().y) } else { b.left_top() + vec2(10.0, 10.0) };
            let q = Rect::from_center_size(c, vec2(13.0, 13.0));
            let rc = ui.interact(q.expand(3.0), Id::unique(("check", self.tab().id, id)), Sense::click());
            p.rect(q, 2, if sel { t.accent } else { t.content }, Stroke::new(1.0, if sel { t.accent } else { t.text2 }), StrokeKind::Inside);
            if sel {
                p.text(c, Align2::CENTER_CENTER, gl::CHECK, glyphs(9.0), t.on_accent);
            }
            if rc.clicked() {
                let tab = self.tab_mut();
                if !tab.sel.remove(&id) {
                    tab.sel.insert(id);
                }
                return;
            }
        }
        if renaming {
            if align == Align::Center {
                name_r = name_r.with_max_y(name_r.top() + 20.0).expand2(vec2(4.0, 0.0));
            }
            return self.rename_box(ui, name_r.shrink2(vec2(0.0, 1.0)).translate(vec2(-2.0, 0.0)), e);
        }
        self.item_input(ui, &resp, i, id, e, mode, name_r, &label);
    }

    #[allow(clippy::too_many_arguments)]
    fn item_input(&mut self, ui: &mut Ui, resp: &Response, i: usize, id: u32, e: &Entry, mode: Mode, name_r: Rect, label: &str) {
        let m = ui.input(|i| i.modifiers);
        let was = self.tab().sel.contains(&id);
        // La selection change des l'appui, comme dans Windows ; si l'element est
        // deja selectionne on attend le relachement (l'utilisateur va peut-etre glisser).
        let pressed = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed());
        if pressed && self.menu.is_none() {
            if !was || m.shift {
                if m.ctrl && !m.shift {
                    self.tab_mut().sel.insert(id);
                    self.tab_mut().anchor = Some(id);
                }
                self.select_at(i, m);
                self.tab_mut().reveal = None;
            } else if m.ctrl && ui.input(|i| i.pointer.primary_pressed()) {
                self.tab_mut().sel.remove(&id);
                self.tab_mut().focus = Some(id);
            }
        }
        if resp.drag_started_by(PointerButton::Primary) && self.tab().sel.contains(&id) && e.drive.is_none() {
            let paths = self.tab().sel_paths();
            let label = if paths.len() == 1 { label.to_string() } else { format!("{} éléments", paths.len()) };
            self.drag = Some(Drag { paths, label, target: None });
        }
        if resp.double_clicked() {
            if m.alt { self.acts.push(Act::Props) } else { self.acts.push(Act::Open) }
        } else if resp.clicked() && !m.ctrl && !m.shift {
            self.select_at(i, m);
            self.tab_mut().reveal = None;
        }
        if resp.clicked_by(PointerButton::Middle) && e.is_dir {
            self.acts.push(Act::Tab(Loc::Dir(e.path.clone())));
        }
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            if !self.tab().sel.contains(&id) {
                self.select_at(i, Modifiers::NONE);
                self.tab_mut().reveal = None;
            }
            self.context_menu(p);
        }
        if self.drag.is_none() && self.menu.is_none() && resp.hovered() {
            let mut s = String::new();
            let clipped = ui.painter().layout_no_wrap(label.into(), font(12.0), self.t.text).size().x > name_r.width() * if mode == Mode::Details { 1.0 } else { 1.9 };
            if clipped {
                s = format!("{label}\n");
            }
            if !e.is_dir {
                s += &format!("Type : {}\nTaille : {}\nModifié le : {}", self.icons.type_name(e), size_short(e.size), format_date(e.modified));
            } else if e.created > 0 {
                s += &format!("Date de création : {}", format_date(e.created));
            }
            let s = s.trim_end();
            if !s.is_empty() {
                resp.clone().on_hover_text_at_pointer(s);
            }
        }
    }

    fn rename_box(&mut self, ui: &mut Ui, r: Rect, e: &Entry) {
        let t = self.t;
        let id = Id::unique(("rename-edit", self.tab().id));
        let Some(mut rn) = self.tab_mut().rename.take() else { return };
        let wide = ui.painter().layout_no_wrap(rn.text.clone(), font(12.0), t.text).size().x + 14.0;
        let r = r.with_max_x(r.right().min(r.left() + wide.max(60.0)));
        ui.painter().rect(r, 2, t.field_edit, Stroke::new(1.0, t.accent), StrokeKind::Inside);
        let resp = edit_line(ui, r.shrink2(vec2(3.0, 0.0)), id, &mut rn.text, "", 12.0);
        if !rn.started {
            rn.started = true;
            resp.request_focus();
            // Seul le nom est preselectionne, pas l'extension.
            let ext = e.ext();
            let n = rn.text.chars().count() - if ext.is_empty() || rn.text.len() <= ext.len() + 1 { 0 } else { ext.chars().count() + 1 };
            select_range(&self.ctx, id, 0, n);
            self.tab_mut().rename = Some(rn);
            return;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        let lost = resp.lost_focus();
        self.tab_mut().rename = Some(rn);
        if lost {
            self.commit_rename();
        }
    }

    /// Rectangle de selection ; renvoie un defilement force pres des bords.
    fn rubber_band(&mut self, ui: &Ui, bg: &Response, area: Rect, layout: &Layout) -> Option<Vec2> {
        let m = ui.input(|i| i.modifiers);
        let scroll = self.tab().scroll;
        let to_content = area.min.to_vec2() - scroll;
        if bg.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(area.min);
            let base = if m.ctrl || m.shift { self.tab().sel.clone() } else { HashSet::new() };
            self.tab_mut().band = Some((from - to_content, base));
        }
        self.tab().band.as_ref()?;
        if !ui.input(|i| i.pointer.primary_down()) {
            self.tab_mut().band = None;
            return None;
        }
        let cur = ui.input(|i| i.pointer.latest_pos())?;
        let tab = self.tab_mut();
        let (from, base) = tab.band.as_ref()?;
        let q = Rect::from_two_pos(*from, cur - to_content);
        let mut sel = base.clone();
        for i in layout.hit(q) {
            if let Some(id) = tab.view.order.get(i) {
                // Ctrl inverse les elements deja choisis.
                if base.contains(id) && m.ctrl {
                    sel.remove(id);
                } else {
                    sel.insert(*id);
                }
            }
        }
        tab.sel = sel;
        let d = if cur.y < area.top() { cur.y - area.top() } else if cur.y > area.bottom() { cur.y - area.bottom() } else { 0.0 };
        if d == 0.0 {
            return None;
        }
        self.ctx.request_repaint();
        let max = (layout.size.y - area.height()).max(0.0);
        Some(vec2(scroll.x, (scroll.y + (d * 0.3).clamp(-40.0, 40.0)).clamp(0.0, max)))
    }

    pub fn context_menu(&mut self, pos: Pos2) {
        let sel = self.tab().selected();
        let (n, modify, writable) = (sel.len(), self.can_modify(), self.tab().dir().is_some());
        let mut v;
        let mut top = vec![];
        if n == 0 {
            v = vec![
                sub("Affichage", Some(Ic::View), self.view_items()),
                sub("Trier par", Some(Ic::Sort), self.sort_items()),
                item("Actualiser", Some(Ic::G(gl::REFRESH)), Act::Refresh).keys("F5"),
                sep(),
                item("Coller", Some(Ic::Paste), Act::Paste(None)).keys("Ctrl+V").on(writable && clipboard::has_files()),
                item("Annuler", Some(Ic::G(gl::UNDO)), Act::Undo).keys("Ctrl+Z").on(self.can_undo()),
            ];
            if writable {
                v.push(sub("Nouveau", Some(Ic::New), new_items()));
                v.push(sep());
                v.push(item("Ouvrir dans le Terminal", Some(Ic::G(gl::TERMINAL)), Act::Terminal));
            }
            v.push(item("Propriétés", Some(Ic::G(gl::PROPS)), Act::Props).keys("Alt+Entrée"));
        } else {
            let one = &sel[0];
            let dirs = sel.iter().all(|e| e.is_dir);
            let files = sel.iter().all(|e| !e.is_dir);
            top = vec![
                (Ic::Cut, "Couper", modify, Act::Cut),
                (Ic::Copy, "Copier", true, Act::Copy),
                (Ic::Rename, "Renommer", modify, Act::Rename),
                (Ic::Share, "Partager", files, Act::Share),
                (Ic::Delete, "Supprimer", modify, Act::Delete),
            ];
            v = vec![item("Ouvrir", Some(Ic::G(if dirs { gl::FOLDER } else { gl::OPEN })), Act::Open).keys("Entrée")];
            if n == 1 && files {
                v.push(item("Ouvrir avec…", Some(Ic::G(gl::OPEN_WITH)), Act::OpenWith));
            }
            if dirs {
                v.push(item("Ouvrir dans un nouvel onglet", Some(Ic::G(gl::NEW_TAB)), Act::OpenTabs));
            }
            if n == 1 && dirs {
                let p = one.path.clone();
                v.push(item("Ouvrir dans une nouvelle fenêtre", Some(Ic::G(gl::NEW_WINDOW)), Act::Window(Some(Loc::Dir(p.clone())))));
                let pinned = self.quick.iter().any(|q| q.pinned && crate::loc::same_path(q.path.as_ref(), &p));
                v.push(if pinned {
                    item("Détacher de Accès rapide", Some(Ic::G(gl::UNPIN)), Act::Verb(p, "unpinfromhome"))
                } else {
                    item("Épingler à Accès rapide", Some(Ic::G(gl::PIN_LINE)), Act::Verb(p, "pintohome"))
                });
            }
            if n == 1 && !one.is_dir && (self.tab().search.is_some() || one.section != 0)
                && let Some(d) = one.path.parent()
            {
                v.push(item("Ouvrir l'emplacement du fichier", Some(Ic::G(gl::FOLDER)), Act::Go(Loc::Dir(d.into()))));
            }
            if n == 1 && is_archive(one) {
                v.push(item("Extraire tout", Some(Ic::G(gl::ZIP)), Act::Unzip));
            } else if modify && writable {
                v.push(item("Compresser dans un fichier ZIP", Some(Ic::G(gl::ZIP)), Act::Zip));
            }
            if n == 1 && one.is_dir && clipboard::has_files() {
                v.push(item("Coller dans ce dossier", Some(Ic::Paste), Act::Paste(Some(one.path.clone()))));
            }
            if self.other_dir().is_some_and(|d| self.tab().dir().as_ref() != Some(&d)) {
                v.push(item("Copier vers l'autre volet", Some(Ic::Dual), Act::ToOther(true)));
                v.push(item("Déplacer vers l'autre volet", Some(Ic::Dual), Act::ToOther(false)).on(modify));
            }
            v.push(item("Copier en tant que chemin d'accès", Some(Ic::G(gl::LINK)), Act::CopyPath));
            v.push(item("Propriétés", Some(Ic::G(gl::PROPS)), Act::Props).keys("Alt+Entrée"));
            if n == 1 && one.is_dir {
                v.push(sep());
                v.push(item("Ouvrir dans le Terminal", Some(Ic::G(gl::TERMINAL)), Act::Terminal));
            }
        }
        v.push(sep());
        v.push(item("Afficher d'autres options", Some(Ic::G(gl::EYE)), Act::Classic(pos)));
        let mut m = Menu::new(pos, v);
        m.top = top;
        self.menu = Some(m);
    }
}
