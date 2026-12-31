//! Menus deroulants et contextuels facon Windows 11.
use super::theme::{Theme, *};
use crate::app::Act;
use eframe::egui::{self, *};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    None,
    Dot,
    Check,
}

#[derive(Clone)]
pub struct Item {
    pub label: String,
    pub icon: Option<Ic>,
    pub tex: Option<TextureId>,
    pub keys: &'static str,
    pub enabled: bool,
    pub mark: Mark,
    pub act: Option<Act>,
    pub sub: Vec<Item>,
    pub sep: bool,
}

pub fn item(label: impl Into<String>, icon: Option<Ic>, act: Act) -> Item {
    Item { label: label.into(), icon, tex: None, keys: "", enabled: true, mark: Mark::None, act: Some(act), sub: vec![], sep: false }
}
pub fn sep() -> Item {
    Item { label: String::new(), icon: None, tex: None, keys: "", enabled: false, mark: Mark::None, act: None, sub: vec![], sep: true }
}
pub fn sub(label: &str, icon: Option<Ic>, sub: Vec<Item>) -> Item {
    Item { sub, act: None, ..item(label, icon, Act::Nop) }
}
impl Item {
    pub fn keys(mut self, k: &'static str) -> Self {
        self.keys = k;
        self
    }
    pub fn on(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn dot(mut self, b: bool) -> Self {
        self.mark = if b { Mark::Dot } else { Mark::None };
        self
    }
    pub fn check(mut self, b: bool) -> Self {
        self.mark = if b { Mark::Check } else { Mark::None };
        self
    }
    fn usable(&self) -> bool {
        self.enabled && !self.sep
    }
}

pub struct Menu {
    pub pos: Pos2,
    /// Rangee d'icones en tete (Couper, Copier, Renommer...).
    pub top: Vec<(Ic, &'static str, bool, Act)>,
    pub items: Vec<Item>,
    /// Sous-menu ouvert et element surligne, par niveau.
    open: Vec<usize>,
    hot: Vec<Option<usize>>,
    hover_since: f64,
    fresh: bool,
    /// Position de la souris lors du dernier appui clavier : tant qu'elle ne
    /// bouge pas, le survol ne reprend pas la main.
    frozen: Option<Pos2>,
}

const ROW: f32 = 30.0;
const SEP: f32 = 7.0;
const PAD: f32 = 4.0;

impl Menu {
    pub fn new(pos: Pos2, items: Vec<Item>) -> Self {
        Menu { pos, top: vec![], items, open: vec![], hot: vec![None], hover_since: 0.0, fresh: true, frozen: None }
    }

    fn level(&self, d: usize) -> &[Item] {
        let mut v = &self.items[..];
        for i in self.open.iter().take(d) {
            match v.get(*i) {
                Some(it) => v = &it.sub,
                None => return &[],
            }
        }
        v
    }

    fn move_hot(&mut self, d: usize, fwd: bool) {
        let v = self.level(d);
        let n = v.len();
        if !v.iter().any(Item::usable) {
            return;
        }
        let mut i = self.hot[d].map_or(if fwd { n - 1 } else { 0 }, |i| i.min(n - 1));
        loop {
            i = if fwd { (i + 1) % n } else { (i + n - 1) % n };
            if v[i].usable() {
                break;
            }
        }
        self.hot[d] = Some(i);
    }

    /// Renvoie Some(action) quand le menu doit se fermer.
    pub fn show(&mut self, ctx: &egui::Context, t: &Theme) -> Option<Act> {
        let screen = ctx.content_rect();
        let mut result: Option<Act> = None;
        // Voile invisible : un clic a cote ferme le menu sans rien declencher.
        let veil = Area::new(Id::unique("menu-veil")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.allocate_response(screen.size(), Sense::click_and_drag())
        });
        let v = veil.inner;
        let pressed_out = v.is_pointer_button_down_on() || v.clicked() || v.secondary_clicked();
        if pressed_out && !self.fresh {
            return Some(Act::Nop);
        }
        self.fresh = false;

        let keys = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let last = self.hot.len() - 1;
        let mouse = ctx.input(|i| i.pointer.latest_pos());
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. }))) {
            self.frozen = mouse;
        } else if self.frozen != mouse {
            self.frozen = None;
        }
        if keys(Key::Escape) {
            if last == 0 {
                return Some(Act::Nop);
            }
            self.open.truncate(last - 1);
            self.hot.truncate(last);
            return None;
        }
        if keys(Key::ArrowDown) {
            self.move_hot(last, true);
        }
        if keys(Key::ArrowUp) {
            self.move_hot(last, false);
        }
        if keys(Key::ArrowLeft) && last > 0 {
            self.open.truncate(last - 1);
            self.hot.truncate(last);
            return None;
        }
        let enter = keys(Key::Enter);
        if enter || keys(Key::ArrowRight) {
            let hot = self.hot[last];
            if let Some(it) = hot.and_then(|i| self.level(last).get(i)).filter(|i| i.usable()) {
                if !it.sub.is_empty() {
                    self.open.truncate(last);
                    self.open.extend(hot);
                    self.hot.push(None);
                    self.move_hot(last + 1, true);
                } else if enter {
                    return it.act.clone().or(Some(Act::Nop));
                }
            }
        }

        let mut anchor = Rect::from_min_size(self.pos, Vec2::ZERO);
        let mut depth = 0;
        while depth <= self.open.len() {
            let items = self.level(depth).to_vec();
            if items.is_empty() {
                break;
            }
            let top = if depth == 0 { self.top.clone() } else { vec![] };
            let (rect, hovered, clicked) = self.panel(ctx, t, depth, &items, &top, anchor, screen);
            if let Some(a) = clicked {
                result = Some(a);
            }
            if let Some((i, _)) = hovered.filter(|_| self.frozen.is_none()) {
                if self.hot.get(depth).copied().flatten() != Some(i) {
                    self.hover_since = ctx.input(|i| i.time);
                    self.hot[depth] = Some(i);
                }
                let settled = ctx.input(|i| i.time) - self.hover_since > 0.18;
                let is_open = self.open.get(depth) == Some(&i);
                if !settled {
                    ctx.request_repaint_after_secs(0.2);
                } else if !is_open {
                    self.open.truncate(depth);
                    self.hot.truncate(depth + 1);
                    if items[i].usable() && !items[i].sub.is_empty() {
                        self.open.push(i);
                        self.hot.push(None);
                    }
                }
            }
            let Some(&o) = self.open.get(depth) else { break };
            anchor = row_rect(&items, o, rect, !top.is_empty());
            depth += 1;
        }
        result
    }

    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn panel(
        &mut self,
        ctx: &egui::Context,
        t: &Theme,
        depth: usize,
        items: &[Item],
        top: &[(Ic, &'static str, bool, Act)],
        anchor: Rect,
        screen: Rect,
    ) -> (Rect, Option<(usize, Rect)>, Option<Act>) {
        let marks = items.iter().any(|i| i.mark != Mark::None);
        let icons = items.iter().any(|i| i.icon.is_some() || i.tex.is_some());
        let left = 10.0 + if marks { 22.0 } else { 0.0 } + if icons { 28.0 } else { 0.0 };
        let measure = Painter::new(ctx.clone(), LayerId::background(), screen);
        let tw = |s: &str| measure.layout_no_wrap(s.into(), font(12.5), t.text).size().x;
        let w = items
            .iter()
            .map(|i| tw(&i.label) + if i.keys.is_empty() { 0.0 } else { tw(i.keys) + 28.0 } + if i.sub.is_empty() { 0.0 } else { 20.0 })
            .fold(110.0f32, f32::max)
            .min(420.0)
            + left
            + 24.0;
        let w = w.max(top.len() as f32 * 42.0 + 8.0);
        let full: f32 = items.iter().map(|i| if i.sep { SEP } else { ROW }).sum::<f32>() + 2.0 * PAD + if top.is_empty() { 0.0 } else { 44.0 };
        let h = full.min(screen.height() - 12.0);
        let mut p = if depth == 0 { anchor.min } else { pos2(anchor.right() + 2.0, anchor.top() - PAD) };
        if p.x + w > screen.right() - 6.0 {
            p.x = if depth == 0 { screen.right() - 6.0 - w } else { anchor.left() - w - 2.0 };
        }
        if p.y + h > screen.bottom() - 6.0 {
            p.y = screen.bottom() - 6.0 - h;
        }
        p = p.max(screen.min + vec2(4.0, 4.0));
        let rect = Rect::from_min_size(p, vec2(w, h));
        let mut hovered = None;
        let mut clicked = None;
        let hot = self.hot.get(depth).copied().flatten();
        let opened = self.open.get(depth).copied();
        Area::new(Id::unique(("menu", depth))).order(Order::Tooltip).fixed_pos(p).constrain(false).fade_in(true).show(ctx, |ui| {
            ui.allocate_rect(rect, Sense::click_and_drag());
            let pt = ui.painter().clone();
            let shadow = epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if t.dark { 110 } else { 50 }) };
            pt.add(shadow.as_shape(rect, 8));
            pt.rect(rect, 8, t.menu, Stroke::new(1.0, t.menu_line), StrokeKind::Inside);
            let mut y = rect.top() + PAD;
            if !top.is_empty() {
                for (k, (ic, tip, on, act)) in top.iter().enumerate() {
                    let r = Rect::from_min_size(pos2(rect.left() + 6.0 + k as f32 * 42.0, y + 2.0), vec2(38.0, 34.0));
                    let resp = ui.interact(r, Id::unique(("menu-top", k)), if *on { Sense::click() } else { Sense::hover() });
                    if *on && resp.hovered() {
                        pt.rect_filled(r, 4, t.btn(resp.is_pointer_button_down_on()));
                    }
                    icon(&pt, r.center(), *ic, t, *on);
                    resp.widget_info(|| WidgetInfo::labeled(Role::Button, *on, tip));
                    if resp.on_hover_text(*tip).clicked() {
                        clicked = Some(act.clone());
                    }
                }
                y += 40.0;
                pt.hline(rect.x_range().shrink(1.0), y, Stroke::new(1.0, t.menu_line));
                y += 4.0;
            }
            let body = Rect::from_min_max(pos2(rect.left(), y), rect.max);
            let mut list = |ui: &mut Ui, mut y: f32| {
                let pt = ui.painter().clone();
                for (i, it) in items.iter().enumerate() {
                    if it.sep {
                        pt.hline(rect.x_range().shrink(1.0), y + SEP / 2.0, Stroke::new(1.0, t.menu_line));
                        y += SEP;
                        continue;
                    }
                    let r = Rect::from_min_size(pos2(rect.left() + PAD, y), vec2(w - 2.0 * PAD, ROW));
                    y += ROW;
                    let resp = ui.interact(r, Id::unique(("menu-item", depth, i)), if it.enabled { Sense::click() } else { Sense::hover() });
                    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, it.enabled, &it.label));
                    if resp.hovered() {
                        hovered = Some((i, r));
                    }
                    if it.enabled && (hot == Some(i) || opened == Some(i)) {
                        pt.rect_filled(r.shrink2(vec2(0.0, 1.0)), 4, t.btn(false));
                    }
                    let c = if it.enabled { t.text } else { t.off };
                    let mut x = r.left() + 10.0;
                    if marks {
                        match it.mark {
                            Mark::Dot => {
                                pt.circle_filled(pos2(x + 5.0, r.center().y), 2.5, c);
                            }
                            Mark::Check => {
                                pt.text(pos2(x + 5.0, r.center().y), Align2::CENTER_CENTER, gl::CHECK, glyphs(11.0), c);
                            }
                            Mark::None => {}
                        }
                        x += 22.0;
                    }
                    if icons {
                        let c = pos2(x + 8.0, r.center().y);
                        if let Some(tx) = it.tex {
                            pt.image(tx, Rect::from_center_size(c, vec2(16.0, 16.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        } else if let Some(ic) = it.icon {
                            icon(&pt, c, ic, t, it.enabled);
                        }
                        x += 28.0;
                    }
                    let tr = Rect::from_min_max(pos2(x, r.top()), pos2(r.right() - 10.0, r.bottom()));
                    text(&pt, tr, &it.label, font(12.5), c, Align::Min);
                    if !it.keys.is_empty() {
                        text(&pt, tr, it.keys, font(12.0), if it.enabled { t.text2 } else { t.off }, Align::Max);
                    }
                    if !it.sub.is_empty() {
                        pt.text(pos2(r.right() - 12.0, r.center().y), Align2::CENTER_CENTER, gl::RIGHT, glyphs(9.0), c);
                    } else if resp.clicked() {
                        clicked = it.act.clone().or(Some(Act::Nop));
                    }
                }
            };
            if full > h {
                let mut child = ui.new_child(UiBuilder::new().max_rect(body).id_salt(("menu-scroll", depth)));
                ScrollArea::vertical().auto_shrink(false).show(&mut child, |ui| {
                    let y = ui.min_rect().top();
                    ui.set_min_height(items.iter().map(|i| if i.sep { SEP } else { ROW }).sum::<f32>() + PAD);
                    list(ui, y);
                });
            } else {
                list(ui, y);
            }
        });
        (rect, hovered, clicked)
    }
}

fn row_rect(items: &[Item], i: usize, panel: Rect, top: bool) -> Rect {
    let y = panel.top() + PAD + if top { 44.0 } else { 0.0 } + items.iter().take(i).map(|i| if i.sep { SEP } else { ROW }).sum::<f32>();
    Rect::from_min_size(pos2(panel.left(), y), vec2(panel.width(), ROW))
}
