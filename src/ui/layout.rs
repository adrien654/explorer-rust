//! Placement des elements, purement geometrique : seuls les elements visibles
//! sont dessines, un dossier de 100 000 fichiers coute autant qu'un petit.
use crate::fs::{Group, Mode};
use eframe::egui::{Rect, Vec2, pos2, vec2};
use std::collections::HashSet;

pub const HEAD: f32 = 32.0;
pub const PAD_X: f32 = 16.0;

#[derive(Clone, Debug)]
pub struct Block {
    pub title: Option<String>,
    pub y: f64,
    pub start: usize,
    pub end: usize,
    pub mode: Mode,
    pub cols: usize,
    /// Lignes par colonne, en mode Liste (rempli de haut en bas).
    pub vrows: usize,
    pub cell: Vec2,
    pub gap: f32,
    pub collapsed: bool,
}

impl Block {
    fn head(&self) -> f64 {
        if self.title.is_some() { HEAD as f64 } else { 0.0 }
    }
    fn height(&self) -> f64 {
        let n = self.end - self.start;
        if self.collapsed {
            return self.head();
        }
        let rows = if self.vrows > 0 { self.vrows.min(n) } else { n.div_ceil(self.cols) };
        self.head() + rows as f64 * (self.cell.y + self.gap) as f64 + if self.title.is_some() { 10.0 } else { 0.0 }
    }
    fn local(&self, k: usize) -> (usize, usize) {
        if self.vrows > 0 { (k / self.vrows, k % self.vrows) } else { (k % self.cols, k / self.cols) }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub blocks: Vec<Block>,
    pub size: Vec2,
    pub n: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

pub struct Params<'a> {
    pub n: usize,
    pub groups: &'a [Group],
    pub collapsed: &'a HashSet<String>,
    pub area: Vec2,
    pub compact: bool,
    pub details_w: f32,
}

pub fn cell(mode: Mode, compact: bool, area_w: f32, details_w: f32) -> (Vec2, f32) {
    match mode {
        Mode::Huge => (vec2(268.0, 306.0), 4.0),
        Mode::Large => (vec2(116.0, 146.0), 4.0),
        Mode::Medium => (vec2(100.0, 98.0), 4.0),
        Mode::Small => (vec2(236.0, 24.0), if compact { 0.0 } else { 4.0 }),
        Mode::List => (vec2(236.0, 24.0), if compact { 0.0 } else { 4.0 }),
        Mode::Details => (vec2(details_w, if compact { 22.0 } else { 24.8 }), if compact { 0.0 } else { 4.8 }),
        Mode::Tiles => (vec2(252.0, 56.0), 4.0),
        Mode::Content => (vec2((area_w - 2.0 * PAD_X).max(200.0), 52.0), 2.0),
    }
}

impl Layout {
    pub fn new(p: &Params, mode: impl Fn(usize) -> Mode) -> Self {
        let mut l = Layout { n: p.n, ..Default::default() };
        let whole = [Group { title: String::new(), start: 0, end: p.n }];
        let grouped = !p.groups.is_empty();
        let groups = if grouped { p.groups } else { &whole[..] };
        let mut y = 4.0f64;
        for (i, g) in groups.iter().enumerate() {
            let mode = mode(i);
            let (cell, gap) = cell(mode, p.compact, p.area.x, p.details_w);
            let end = g.end.min(p.n);
            let mut b = Block {
                title: grouped.then(|| g.title.clone()),
                y,
                start: g.start.min(end),
                end,
                mode,
                cols: 1,
                vrows: 0,
                cell,
                gap,
                collapsed: grouped && p.collapsed.contains(&g.title),
            };
            match mode {
                Mode::Details | Mode::Content => {}
                Mode::List if !grouped => b.vrows = (((p.area.y - 14.0) / (cell.y + gap)) as usize).max(1),
                _ => b.cols = (((p.area.x - PAD_X * 2.0 + gap) / (cell.x + gap)) as usize).max(1),
            }
            y += b.height();
            let w = if b.vrows > 0 { (b.end - b.start).div_ceil(b.vrows) } else { b.cols };
            l.size.x = l.size.x.max(PAD_X + w as f32 * (cell.x + gap));
            l.blocks.push(b);
        }
        l.size.y = y as f32 + 8.0;
        l
    }

    fn block_of(&self, i: usize) -> Option<&Block> {
        let k = self.blocks.partition_point(|b| b.end <= i);
        self.blocks.get(k).filter(|b| b.start <= i && i < b.end)
    }

    /// Rectangle de l'element `i`, relatif a la position de defilement `off`.
    pub fn rect(&self, i: usize, off: Vec2) -> Option<Rect> {
        let b = self.block_of(i).filter(|b| !b.collapsed)?;
        let (c, r) = b.local(i - b.start);
        let x = PAD_X + c as f32 * (b.cell.x + b.gap) - off.x;
        let y = b.y + b.head() + r as f64 * (b.cell.y + b.gap) as f64 - off.y as f64;
        Some(Rect::from_min_size(pos2(x, y as f32), b.cell))
    }

    pub fn mode_of(&self, i: usize) -> Mode {
        self.block_of(i).map_or(Mode::Details, |b| b.mode)
    }

    /// Elements touchant `area` (coordonnees du contenu, non defilees).
    pub fn hit(&self, area: Rect) -> Vec<usize> {
        let mut out = Vec::new();
        for b in self.blocks.iter().filter(|b| !b.collapsed && b.end > b.start) {
            let top = b.y + b.head();
            let (sy, sx) = ((b.cell.y + b.gap) as f64, b.cell.x + b.gap);
            let r0 = ((area.top() as f64 - top) / sy).floor().max(0.0) as usize;
            let r1 = (area.bottom() as f64 - top) / sy;
            let c1 = (area.right() - PAD_X) / sx;
            if r1 < 0.0 || c1 < 0.0 {
                continue;
            }
            let c0 = ((area.left() - PAD_X) / sx).floor().max(0.0) as usize;
            let (r1, c1) = (r1 as usize, c1 as usize);
            let n = b.end - b.start;
            let mut push = |k: usize| {
                if k < n
                    && let Some(r) = self.rect(b.start + k, Vec2::ZERO)
                    && r.intersects(area)
                {
                    out.push(b.start + k);
                }
            };
            if b.vrows > 0 {
                for c in c0..=c1.min(n / b.vrows) {
                    for r in r0..=r1.min(b.vrows - 1) {
                        push(c * b.vrows + r);
                    }
                }
            } else {
                for r in r0..=r1.min(n / b.cols) {
                    for c in c0..=c1.min(b.cols - 1) {
                        push(r * b.cols + c);
                    }
                }
            }
        }
        out
    }

    /// Element atteint au clavier depuis `i`.
    pub fn step(&self, i: usize, d: Dir) -> usize {
        let Some(b) = self.block_of(i) else { return i.min(self.n.saturating_sub(1)) };
        let (fwd, by) = match (d, b.vrows > 0) {
            (Dir::Up, true) => (false, 1),
            (Dir::Down, true) => (true, 1),
            (Dir::Left, true) => (false, b.vrows),
            (Dir::Right, true) => (true, b.vrows),
            (Dir::Up, false) => (false, b.cols),
            (Dir::Down, false) => (true, b.cols),
            (Dir::Left, false) => (false, 1),
            (Dir::Right, false) => (true, 1),
        };
        if fwd {
            if i + by < b.end {
                return i + by;
            }
            // Derniere ligne incomplete, puis groupe suivant deplie.
            let last_row = b.vrows == 0 && b.local(i - b.start).1 < b.local(b.end - 1 - b.start).1;
            if last_row {
                return b.end - 1;
            }
            self.blocks.iter().find(|x| x.start >= b.end && x.end > x.start && !x.collapsed).map_or(i, |x| {
                let c = if by == 1 { 0 } else { b.local(i - b.start).0 };
                (x.start + c).min(x.end - 1)
            })
        } else {
            if i >= b.start + by {
                return i - by;
            }
            self.blocks.iter().rev().find(|x| x.end <= b.start && x.end > x.start && !x.collapsed).map_or(i, |x| x.end - 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(n: usize, mode: Mode, groups: &[Group]) -> Layout {
        let c = HashSet::new();
        Layout::new(&Params { n, groups, collapsed: &c, area: vec2(900.0, 500.0), compact: false, details_w: 600.0 }, |_| mode)
    }
    const ALL: [Mode; 8] = [Mode::Huge, Mode::Large, Mode::Medium, Mode::Small, Mode::List, Mode::Details, Mode::Tiles, Mode::Content];

    #[test]
    fn hit_matches_brute_force() {
        let groups = [Group { title: "a".into(), start: 0, end: 7 }, Group { title: "b".into(), start: 7, end: 53 }];
        for m in ALL {
            for g in [&groups[..], &[]] {
                let l = layout(53, m, g);
                for (x, y, w, h) in [(0.0, 0.0, 900.0, 500.0), (130.0, 90.0, 1.0, 1.0), (-50.0, -50.0, 10.0, 10.0), (300.0, 200.0, 5000.0, 9000.0)] {
                    let a = Rect::from_min_size(pos2(x, y), vec2(w, h));
                    let mut got = l.hit(a);
                    got.sort();
                    let want: Vec<_> = (0..53).filter(|i| l.rect(*i, Vec2::ZERO).unwrap().intersects(a)).collect();
                    assert_eq!(got, want, "{m:?} {a:?}");
                }
            }
        }
    }

    #[test]
    fn steps_stay_in_bounds() {
        let groups = [Group { title: "a".into(), start: 0, end: 5 }, Group { title: "b".into(), start: 5, end: 6 }, Group { title: "c".into(), start: 6, end: 30 }];
        for m in ALL {
            for g in [&groups[..], &[]] {
                let l = layout(30, m, g);
                for i in 0..30 {
                    for d in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
                        assert!(l.step(i, d) < 30);
                    }
                }
            }
        }
        let l = layout(0, Mode::Large, &[]);
        assert_eq!(l.step(0, Dir::Down), 0);
        assert!(l.hit(Rect::EVERYTHING.intersect(Rect::from_min_size(pos2(0.0, 0.0), vec2(1e4, 1e4)))).is_empty());
        assert!(l.rect(3, Vec2::ZERO).is_none());
    }

    #[test]
    fn huge_folder_is_cheap() {
        let l = layout(1_000_000, Mode::Details, &[]);
        let t = std::time::Instant::now();
        let v = l.hit(Rect::from_min_size(pos2(0.0, 2.0e7), vec2(900.0, 500.0)));
        assert!(v.len() < 40 && !v.is_empty());
        assert!(t.elapsed().as_millis() < 50);
    }
}
