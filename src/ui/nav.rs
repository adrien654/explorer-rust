//! Volet de navigation : Accueil, Acces rapide, Ce PC, Reseau.
use super::bars::image;
use super::menu::*;
use super::theme::*;
use crate::app::*;
use crate::loc::{Loc, same_path};
use eframe::egui::*;

enum Row {
    Sep,
    Item { loc: Loc, label: String, depth: u32, pinned: bool, tree: bool, quick: bool },
}

impl App {
    fn nav_rows(&self) -> Vec<Row> {
        let top = |loc: Loc, tree| Row::Item { label: self.title(&loc), loc, depth: 0, pinned: false, tree, quick: false };
        let mut v = vec![top(Loc::Home, false), top(Loc::Gallery, false)];
        if let Some(o) = &self.known.onedrive {
            self.branch(&mut v, top(Loc::Dir(o.clone()), true));
        }
        v.push(Row::Sep);
        if self.quick.is_empty() {
            // Liste du Shell pas encore recue : les dossiers habituels suffisent.
            for (n, p) in &self.known.list {
                v.push(Row::Item { loc: Loc::Dir(p.clone()), label: (*n).into(), depth: 0, pinned: true, tree: false, quick: true });
            }
        }
        for q in self.quick.iter().filter(|q| q.folder) {
            v.push(Row::Item { loc: Loc::Dir(q.path.clone().into()), label: q.name.clone(), depth: 0, pinned: q.pinned, tree: false, quick: true });
        }
        v.push(Row::Sep);
        self.branch(&mut v, top(Loc::ThisPc, true));
        self.branch(&mut v, top(Loc::Network, true));
        v
    }

    fn branch(&self, v: &mut Vec<Row>, r: Row) {
        let Row::Item { loc, depth, .. } = &r else { return };
        let (b, depth) = (self.tree.get(&loc.to_key()), *depth);
        v.push(r);
        // Profondeur bornee : une jonction cyclique ne deplie pas a l'infini.
        if let Some(Branch { open: true, kids: Some(kids) }) = b
            && depth < 40
        {
            for k in kids {
                self.branch(v, Row::Item { loc: k.loc.clone(), label: k.label.clone(), depth: depth + 1, pinned: false, tree: true, quick: false });
            }
        }
    }

    pub fn nav_pane(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let rows = self.nav_rows();
        let h = if self.set.compact { 26.0 } else { 32.0 };
        let mut c = ui.new_child(UiBuilder::new().max_rect(r).id_salt("nav"));
        c.set_clip_rect(r);
        ScrollArea::vertical().id_salt("nav-scroll").auto_shrink(false).show_viewport(&mut c, |ui, vp| {
            ui.set_min_height(rows.len() as f32 * h + 14.0);
            let o = ui.min_rect().min;
            let p = ui.painter().clone();
            let cur = self.tab().loc.clone();
            let mut marked = false;
            for (i, row) in rows.iter().enumerate() {
                let y = 7.0 + i as f32 * h;
                let Row::Item { loc, label, depth, pinned, tree, quick } = row else {
                    p.hline(r.left() + 11.0..=r.right() - 26.0, o.y + y + h / 2.0, Stroke::new(1.0, t.line));
                    continue;
                };
                let here = !marked && *loc == cur;
                marked |= here;
                if y + h < vp.top() || y > vp.bottom() {
                    continue;
                }
                let b = Rect::from_min_max(pos2(r.left() + 4.0, o.y + y), pos2(r.right() - 12.0, o.y + y + h)).shrink2(vec2(0.0, 0.5));
                let id = Id::unique(("nav", i, loc.to_key()));
                let resp = ui.interact(b, id, Sense::click());
                resp.widget_info(|| WidgetInfo::selected(Role::TreeItem, true, here, label));
                let over = matches!(loc, Loc::Dir(_)) && self.over(ui, b);
                if over {
                    self.drop_target(loc);
                }
                if here || over || resp.hovered() {
                    p.rect_filled(b, 4, if here { t.sel } else { t.hover });
                }
                let x = b.left() + (*depth as f32 * 14.0).min(r.width() * 0.5);
                let cy = b.center().y;
                if *tree {
                    let key = loc.to_key();
                    let br = self.tree.get(&key);
                    let (open, leaf) = (br.is_some_and(|b| b.open), br.and_then(|b| b.kids.as_ref()).is_some_and(|k| k.is_empty()));
                    if !leaf {
                        let cr = Rect::from_center_size(pos2(x + 14.0, cy), vec2(22.0, h));
                        let rc = ui.interact(cr, id.with("chev"), Sense::click());
                        rc.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {label}", if open { "Réduire" } else { "Développer" })));
                        let col = if rc.hovered() { t.icon_accent } else { t.text2 };
                        p.text(cr.center(), Align2::CENTER_CENTER, if open { gl::DOWN } else { gl::RIGHT }, glyphs(9.0), col);
                        if rc.clicked() || resp.double_clicked() {
                            self.tree.entry(key).or_default().open = !open;
                            if !open {
                                self.load_kids(loc);
                            }
                        }
                    }
                }
                self.loc_icon(&p, loc, pos2(x + 39.0, cy), 16.0);
                let right = if *pinned { b.right() - 20.0 } else { b.right() - 4.0 };
                text(&p, Rect::from_min_max(pos2(x + 51.0, b.top()), pos2(right, b.bottom())), label, font(12.0), t.text, Align::Min);
                if *pinned {
                    p.text(pos2(b.right() - 9.0, cy), Align2::CENTER_CENTER, gl::PIN, glyphs(11.0), t.text2);
                }
                if resp.clicked() {
                    self.acts.push(Act::Go(loc.clone()));
                }
                if resp.clicked_by(PointerButton::Middle) {
                    self.acts.push(Act::Tab(loc.clone()));
                }
                if resp.secondary_clicked()
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    let mut v = vec![
                        item("Ouvrir", Some(Ic::G(gl::FOLDER)), Act::Go(loc.clone())),
                        item("Ouvrir dans un nouvel onglet", Some(Ic::G(gl::NEW_TAB)), Act::Tab(loc.clone())),
                        item("Ouvrir dans une nouvelle fenêtre", Some(Ic::G(gl::NEW_WINDOW)), Act::Window(Some(loc.clone()))),
                    ];
                    if let Loc::Dir(p) = loc {
                        v.push(sep());
                        let is_pinned = *quick && *pinned || self.quick.iter().any(|q| q.pinned && same_path(q.path.as_ref(), p));
                        v.push(if is_pinned {
                            item("Détacher de Accès rapide", Some(Ic::G(gl::UNPIN)), Act::Verb(p.clone(), "unpinfromhome"))
                        } else {
                            item("Épingler à Accès rapide", Some(Ic::G(gl::PIN_LINE)), Act::Verb(p.clone(), "pintohome"))
                        });
                        v.push(item("Propriétés", Some(Ic::G(gl::PROPS)), Act::Verb(p.clone(), "properties")));
                    }
                    self.menu = Some(Menu::new(pos, v));
                }
                if label.len() > 20 {
                    resp.on_hover_text(label);
                }
            }
        });
    }

    pub fn entry_icon(&mut self, p: &Painter, e: &crate::fs::Entry, r: Rect, thumb: bool, tint: Color32) {
        let px = self.px(r.width());
        if let Some((t, is_thumb)) = self.icons.entry(e, px, thumb) {
            super::bars::image_tint(p, &t, r, tint);
            let _ = is_thumb;
        } else if thumb && let Some(t) = self.icons.folder(self.px(48.0)).filter(|_| e.is_dir) {
            image(p, &t, r);
        }
    }
}
