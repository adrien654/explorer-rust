//! Cache d'icones et de miniatures. Une demande ne bloque jamais : l'image
//! apparait quand le processus enfant l'a produite.
use crate::fs::*;
use crate::shell::host::*;
use crate::shell::proto::Req;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, RwLock};
use std::time::Duration;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Id {
    Folder(u32),
    Ext(String, u32),
    Path(String, u32),
    Thumb(String, u64, u32),
}

enum State {
    Pending(Arc<AtomicU64>),
    Ready(TextureHandle, Arc<AtomicU64>),
    Failed,
}

/// Libelle de type par extension ("" = dossier), partage avec les fils de tri.
pub type Types = Arc<RwLock<HashMap<String, String>>>;

pub struct Icons {
    ctx: egui::Context,
    map: HashMap<Id, State>,
    icons: Pool<Id>,
    thumbs: Pool<Id>,
    rx: Receiver<Done<Id>>,
    pub types: Types,
    /// Noms localises (« Utilisateurs » pour C:\Users).
    pub names: HashMap<String, String>,
}

/// Au-dela, les images non affichees recemment sont liberees.
const MAX_TEXTURES: usize = 1500;

impl Icons {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let sink = {
            let ctx = ctx.clone();
            move |d| {
                let _ = tx.send(d);
                ctx.request_repaint();
            }
        };
        Icons {
            ctx: ctx.clone(),
            map: HashMap::new(),
            icons: Pool::new(1, Duration::from_secs(6), sink.clone()),
            thumbs: Pool::new(2, Duration::from_secs(12), sink),
            rx,
            types: Default::default(),
            names: HashMap::new(),
        }
    }

    pub fn poll(&mut self) {
        let mut budget = 64; // televersements par image : garde le defilement fluide
        while budget > 0 {
            let Ok(d) = self.rx.try_recv() else { return };
            budget -= 1;
            match d {
                Done::Dropped(id) => {
                    self.map.remove(&id);
                }
                Done::Failed(id) => {
                    self.map.insert(id, State::Failed);
                }
                Done::Ok(id, r, data) => {
                    if let Some(t) = r.type_name {
                        let key = match &id {
                            Id::Folder(_) => Some(String::new()),
                            Id::Ext(e, _) => Some(e.clone()),
                            Id::Path(p, _) => {
                                Path::new(p).extension().filter(|_| p.contains('\\')).map(|e| e.to_string_lossy().to_lowercase())
                            }
                            _ => None,
                        };
                        if let (Some(k), Ok(mut m)) = (key, self.types.write()) {
                            m.entry(k).or_insert(t);
                        }
                    }
                    if let (Id::Path(p, _), Some(n)) = (&id, r.display) {
                        self.names.insert(p.clone(), n);
                    }
                    let size = [r.w as usize, r.h as usize];
                    if size[0] * size[1] * 4 != data.len() || data.is_empty() {
                        self.map.insert(id, State::Failed);
                        continue;
                    }
                    let img = ColorImage::from_rgba_premultiplied(size, &data);
                    let tex = self.ctx.load_texture("shell", img, TextureOptions::LINEAR);
                    self.map.insert(id, State::Ready(tex, Arc::new(AtomicU64::new(FRAME.load(Relaxed)))));
                }
            }
        }
        self.ctx.request_repaint();
    }

    /// A appeler une fois par image.
    pub fn trim(&mut self) {
        if self.map.len() <= MAX_TEXTURES {
            return;
        }
        let now = FRAME.load(Relaxed);
        self.map.retain(|_, s| match s {
            State::Ready(_, seen) => seen.load(Relaxed) + 120 > now,
            State::Pending(_) => true,
            State::Failed => false,
        });
    }

    /// Oublie les images d'un dossier (F5).
    pub fn forget(&mut self, dir: &str) {
        self.map.retain(|id, _| !matches!(id, Id::Path(p, _) | Id::Thumb(p, _, _) if p.starts_with(dir)) || matches!(id, Id::Folder(_)));
    }

    fn get(&mut self, id: Id, make: impl FnOnce() -> Req) -> Option<TextureHandle> {
        let now = FRAME.load(Relaxed);
        match self.map.get(&id) {
            Some(State::Ready(t, seen)) => {
                seen.store(now, Relaxed);
                Some(t.clone())
            }
            Some(State::Pending(w)) => {
                w.store(now, Relaxed);
                None
            }
            Some(State::Failed) => None,
            None => {
                let w = Arc::new(AtomicU64::new(now));
                self.map.insert(id.clone(), State::Pending(w.clone()));
                let pool = if matches!(id, Id::Thumb(..)) { &self.thumbs } else { &self.icons };
                pool.push(Job { key: id, req: make(), wanted: Some(w) });
                None
            }
        }
    }

    pub fn path(&mut self, p: &str, px: u32) -> Option<TextureHandle> {
        self.get(Id::Path(p.into(), px), || Req::Icon { path: p.into(), size: px, dir: true })
    }

    pub fn folder(&mut self, px: u32) -> Option<TextureHandle> {
        self.get(Id::Folder(px), || Req::Icon { path: generic_folder(), size: px, dir: true })
    }

    /// Icone d'un element ; miniature en priorite si `thumb`.
    pub fn entry(&mut self, e: &Entry, px: u32, thumb: bool) -> Option<(TextureHandle, bool)> {
        let p = e.path.to_string_lossy();
        if thumb && e.drive.is_none() {
            let (size, cache_only) = (px, e.is_cloud_only());
            let t = self.get(Id::Thumb(p.to_string(), e.modified, px), || Req::Thumb { path: p.to_string(), size, cache_only });
            if let Some(t) = t {
                return Some((t, true));
            }
        }
        let t = if e.drive.is_some() {
            self.path(&p, px)
        } else if e.is_dir {
            // Seuls les dossiers « lecture seule » ou « systeme » peuvent avoir
            // une icone personnalisee (desktop.ini).
            if e.attrs & (A_READONLY | A_SYSTEM) != 0 || e.section != 0 { self.path(&p, px) } else { None }.or_else(|| self.folder(px))
        } else {
            let ext = e.ext().to_lowercase();
            if matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "cur" | "ani" | "scr" | "cpl") {
                self.get(Id::Path(p.to_string(), px), || Req::Icon { path: p.to_string(), size: px, dir: false })
            } else {
                self.get(Id::Ext(ext.clone(), px), || Req::Ext { ext, size: px })
            }
        };
        t.map(|t| (t, false))
    }

    pub fn type_name(&self, e: &Entry) -> String {
        type_name(&self.types, e)
    }
}

pub fn type_name(types: &Types, e: &Entry) -> String {
    if e.drive.is_some() {
        return "Disque local".into();
    }
    let ext = e.ext().to_lowercase();
    if let Ok(m) = types.read()
        && let Some(t) = m.get(&ext)
    {
        return t.clone();
    }
    match (e.is_dir, ext.is_empty()) {
        (true, _) => "Dossier de fichiers".into(),
        (_, true) => "Fichier".into(),
        _ => format!("Fichier {}", ext.to_uppercase()),
    }
}

/// Un dossier ordinaire toujours present, modele de l'icone jaune standard.
fn generic_folder() -> String {
    std::env::var("SystemRoot").map(|r| r + r"\System32").unwrap_or_else(|_| r"C:\Windows\System32".into())
}
