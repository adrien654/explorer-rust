//! Cache d'icones et de miniatures. Une demande ne bloque jamais : l'image
//! apparait quand le processus enfant l'a produite.
use crate::fs::*;
use crate::shell::host::*;
use crate::shell::proto::Req;
use crate::shell::util::on_network;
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
    /// Sans image ; derniere fois ou on l'a voulue.
    Failed(u64),
}

/// Libelle de type par extension ("" = dossier), partage avec les fils de tri.
pub type Types = Arc<RwLock<HashMap<String, String>>>;

pub struct Icons {
    ctx: egui::Context,
    map: HashMap<Id, State>,
    icons: Pool<Id>,
    /// A part : un programme a l'icone piegee ne retarde pas les autres.
    kinds: Pool<Id>,
    thumbs: Pool<Id>,
    /// Tout ce qui est sur un serveur : s'il est muet, lui seul attend.
    far: Pool<Id>,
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
            icons: Pool::new(1, Duration::from_secs(6), Some(Kind::Files), sink.clone()),
            kinds: Pool::new(1, Duration::from_secs(6), Some(Kind::Types), sink.clone()),
            thumbs: Pool::new(2, Duration::from_secs(12), None, sink.clone()),
            far: Pool::new(2, Duration::from_secs(12), None, sink),
            rx,
            types: Default::default(),
            names: HashMap::new(),
        }
    }

    pub fn poll(&mut self) {
        // Temps borne par image : garde le defilement fluide.
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(5) {
            let Ok(d) = self.rx.try_recv() else { return };
            match d {
                Done::Dropped(id) | Done::Lost(id) => {
                    self.map.remove(&id);
                }
                Done::Failed(id) => {
                    self.map.insert(id, State::Failed(FRAME.load(Relaxed)));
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
                        self.map.insert(id, State::Failed(FRAME.load(Relaxed)));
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

    #[cfg(feature = "uitest")]
    pub fn pending(&self) -> usize {
        self.map.values().filter(|s| matches!(s, State::Pending(_))).count()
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
            // L'oublier alors qu'il est a l'ecran le ferait redemander sans fin.
            State::Failed(seen) => *seen + 120 > now,
        });
    }

    /// Oublie les images d'un dossier (F5).
    pub fn forget(&mut self, dir: &str) {
        self.map.retain(|id, _| !matches!(id, Id::Path(p, _) | Id::Thumb(p, _, _) if p.starts_with(dir)) || matches!(id, Id::Folder(_)));
    }

    fn get(&mut self, id: Id, make: impl FnOnce() -> Req) -> Option<TextureHandle> {
        let now = FRAME.load(Relaxed);
        match self.map.get_mut(&id) {
            Some(State::Ready(t, seen)) => {
                seen.store(now, Relaxed);
                Some(t.clone())
            }
            Some(State::Pending(w)) => {
                w.store(now, Relaxed);
                None
            }
            Some(State::Failed(seen)) => {
                *seen = now;
                None
            }
            None => {
                let w = Arc::new(AtomicU64::new(now));
                self.map.insert(id.clone(), State::Pending(w.clone()));
                let pool = match &id {
                    Id::Path(p, _) | Id::Thumb(p, ..) if on_network(p) => &self.far,
                    Id::Thumb(..) => &self.thumbs,
                    Id::Ext(..) => &self.kinds,
                    _ => &self.icons,
                };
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
        // Accueil : montrer un element recent ne doit pas contacter son serveur.
        let far = e.section != 0 && crate::shell::secure::is_remote(&e.path);
        if thumb && e.drive.is_none() && !far {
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
            if !far && (e.attrs & (A_READONLY | A_SYSTEM) != 0 || e.section != 0) { self.path(&p, px) } else { None }.or_else(|| self.folder(px))
        } else {
            let ext = e.ext().to_lowercase();
            if !far && matches!(ext.as_str(), "exe" | "lnk" | "ico" | "url" | "cur" | "ani" | "scr" | "cpl") {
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
