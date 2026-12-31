//! Volet Details et volet de visualisation.
use super::theme::*;
use crate::app::*;
use crate::fs::*;
use crate::settings::Pane;
use crate::shell::util::format_date;
use eframe::egui::*;

const TEXT: [&str; 40] = [
    "txt", "md", "log", "rs", "toml", "json", "js", "ts", "tsx", "jsx", "css", "html", "htm", "xml", "yml", "yaml", "ini", "cfg", "conf", "py", "c", "h", "cpp",
    "hpp", "cs", "java", "go", "sh", "bat", "cmd", "ps1", "sql", "csv", "lua", "php", "rb", "kt", "swift", "gitignore", "lock",
];
const PREVIEW_BYTES: u64 = 64 * 1024;

impl App {
    pub fn details_pane(&mut self, ui: &mut Ui, r: Rect) {
        let t = self.t;
        let sel: Vec<Entry> = self.tab().selected().into_iter().take(2).cloned().collect();
        let count = self.tab().sel.len();
        let mut c = ui.new_child(UiBuilder::new().max_rect(r.shrink(16.0)).id_salt("pane"));
        c.set_clip_rect(r);
        if count != 1 {
            let p = c.painter().clone();
            if count > 1 {
                p.text(pos2(r.center().x, r.top() + 60.0), Align2::CENTER_CENTER, format!("{count} éléments sélectionnés"), semibold(15.0), t.text);
            } else {
                let loc = self.tab().loc.clone();
                self.loc_icon(&p, &loc, pos2(r.center().x, r.top() + 90.0), 96.0);
                let title = self.title(&loc);
                p.text(pos2(r.center().x, r.top() + 160.0), Align2::CENTER_CENTER, title, semibold(15.0), t.text);
                let g = elided(&p, "Sélectionnez un seul fichier pour obtenir plus d'informations.", font(12.0), t.text2, r.width() - 40.0, 3);
                p.galley(pos2(r.center().x - g.size().x / 2.0, r.top() + 184.0), g, t.text2);
            }
            return;
        }
        let Some(e) = sel.into_iter().next() else { return };
        let is_text = !e.is_dir && !e.is_cloud_only() && e.attrs & A_REPARSE == 0 && TEXT.contains(&e.ext().to_lowercase().as_str());
        if self.set.pane == Pane::Preview && is_text {
            if self.preview.as_ref().is_none_or(|p| p.0 != e.path) {
                self.preview = Some((e.path.clone(), None));
                let path = e.path.clone();
                self.bg(move |tx| {
                    let text = read_head(&path);
                    tx(Ev::Preview { path, text });
                });
            }
            if let Some((_, Some(s))) = &self.preview {
                ScrollArea::both().id_salt(("preview", &e.path)).auto_shrink(false).show(&mut c, |ui| {
                    ui.add(Label::new(RichText::new(s).font(FontId::monospace(11.5)).color(t.text)).selectable(true).wrap_mode(TextWrapMode::Extend));
                });
            }
            return;
        }
        let big = if self.set.pane == Pane::Preview { r.width() - 32.0 } else { (r.width() - 32.0).min(220.0) };
        let label = self.label(&e).to_string();
        let kind = self.icons.type_name(&e);
        let info = self.set.pane == Pane::Details;
        ScrollArea::vertical().id_salt("pane-scroll").auto_shrink(false).show(&mut c, |ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(ui.available_width(), big.min(420.0)), Sense::hover());
            // Taille demandee par paliers : redimensionner ne relance pas tout.
            let q = Rect::from_center_size(ir.center(), Vec2::splat(ir.width().min(ir.height())));
            let px = (self.px(q.width()) / 64 * 64).max(64);
            if let Some((tx, _)) = self.icons.entry(&e, px, true) {
                super::bars::image(ui.painter(), &tx, if tx.resolution_vec2().max_elem() < 100.0 { q.shrink(q.width() * 0.25) } else { q });
            }
            ui.add_space(14.0);
            ui.add(Label::new(RichText::new(&label).font(semibold(16.0)).color(t.text)).wrap());
            ui.add_space(12.0);
            if !info {
                return;
            }
            ui.label(RichText::new("Détails").font(semibold(13.0)).color(t.text));
            ui.add_space(6.0);
            let mut line = |k: &str, v: String| {
                if v.is_empty() {
                    return;
                }
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(vec2(104.0, 16.0), Layout::left_to_right(Align::Min), |ui| {
                        ui.set_min_width(104.0);
                        ui.label(RichText::new(k).font(font(12.0)).color(t.text2));
                    });
                    ui.add(Label::new(RichText::new(v).font(font(12.0)).color(t.text)).wrap());
                });
                ui.add_space(4.0);
            };
            line("Type", kind.clone());
            if let Some((total, free)) = e.drive {
                line("Espace libre", size_short(free));
                line("Taille totale", size_short(total));
            } else if !e.is_dir {
                line("Taille", format!("{} ({} octets)", size_short(e.size), thousands(e.size)));
            }
            line("Emplacement", e.path.parent().map(|p| p.display().to_string()).unwrap_or_default());
            line("Modifié le", format_date(e.modified));
            line("Créé le", format_date(e.created));
            let a: Vec<&str> = [(A_READONLY, "Lecture seule"), (A_HIDDEN, "Caché"), (A_SYSTEM, "Système")].iter().filter(|x| e.attrs & x.0 != 0 && !(e.is_dir && x.0 == A_READONLY)).map(|x| x.1).collect();
            line("Attributs", a.join(", "));
        });
    }
}

/// Debut d'un fichier texte ; None si le contenu semble binaire.
fn read_head(p: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut b = Vec::new();
    std::fs::File::open(p).ok()?.take(PREVIEW_BYTES).read_to_end(&mut b).ok()?;
    if b.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some(String::from_utf16_lossy(&u));
    }
    if b.contains(&0) {
        return None;
    }
    // Une ligne interminable (JS minifie) couterait cher a mettre en page.
    let s = String::from_utf8_lossy(&b);
    Some(s.trim_start_matches('\u{feff}').lines().take(1500).map(|l| l.chars().take(400).collect::<String>()).collect::<Vec<_>>().join("\n"))
}
