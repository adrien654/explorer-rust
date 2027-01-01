//! Taille des dossiers, calculee en arriere-plan pour ce qui est a l'ecran.
use crate::fs::{A_REPARSE, Cancel};
use crate::shell::secure::is_remote;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
struct Known {
    bytes: u64,
    done: bool,
    at: Instant,
    stale: bool,
}

#[derive(Default)]
struct State {
    /// Pile : la derniere demande (le haut de la liste) passe d'abord.
    todo: Vec<PathBuf>,
    queued: HashSet<PathBuf>,
    running: HashMap<PathBuf, Cancel>,
    known: HashMap<PathBuf, Known>,
}

#[derive(Default)]
struct Shared {
    s: Mutex<State>,
    wake: Condvar,
    /// Vient de terminer tout ce qui etait demande.
    drained: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Sizes {
    sh: Arc<Shared>,
    ctx: egui::Context,
    started: bool,
}

const RETRY: Duration = Duration::from_secs(15);

impl Sizes {
    pub fn new(ctx: &egui::Context) -> Self {
        Sizes { sh: Default::default(), ctx: ctx.clone(), started: false }
    }

    /// Taille connue (et si elle est definitive) ; lance le calcul au besoin.
    pub fn get(&mut self, p: &Path) -> Option<(u64, bool)> {
        if is_remote(p) {
            return None;
        }
        let mut s = self.sh.lock();
        let k = s.known.get(p).copied();
        let fresh = k.is_some_and(|k| k.done && !(k.stale && k.at.elapsed() > RETRY));
        if !fresh && !s.running.contains_key(p) && s.queued.insert(p.into()) {
            s.todo.push(p.into());
            self.sh.wake.notify_one();
            if !self.started {
                self.started = true;
                for _ in 0..2 {
                    let (sh, ctx) = (self.sh.clone(), self.ctx.clone());
                    let _ = std::thread::Builder::new().name("tailles".into()).spawn(move || run(&sh, &ctx));
                }
            }
        }
        k.map(|k| (k.bytes, k.done))
    }

    /// Un dossier affiche a change : ses tailles sont a verifier.
    pub fn touch(&self) {
        self.sh.lock().known.values_mut().for_each(|k| k.stale = true);
    }

    pub fn forget(&self) {
        self.sh.lock().known.clear();
    }

    /// Abandonne ce qui n'est plus a l'ecran.
    pub fn keep_only(&self, shown: impl Fn(&Path) -> bool) {
        let mut s = self.sh.lock();
        s.todo.retain(|p| shown(p));
        s.queued = s.todo.iter().cloned().collect();
        s.running.iter().filter(|(p, _)| !shown(p)).for_each(|(_, c)| c.cancel());
        if s.known.len() > 50_000 {
            s.known.retain(|p, _| shown(p));
        }
    }

    pub fn take_drained(&self) -> bool {
        self.sh.drained.swap(false, Relaxed)
    }

    /// Copie des tailles definitives, pour trier.
    pub fn table(&self) -> HashMap<PathBuf, u64> {
        self.sh.lock().known.iter().filter(|(_, k)| k.done).map(|(p, k)| (p.clone(), k.bytes)).collect()
    }
}

fn run(sh: &Shared, ctx: &egui::Context) {
    loop {
        let (dir, cancel) = {
            let mut s = sh.lock();
            loop {
                if let Some(d) = s.todo.pop() {
                    let c = Cancel::default();
                    s.queued.remove(&d);
                    s.running.insert(d.clone(), c.clone());
                    break (d, c);
                }
                s = sh.wake.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        };
        let put = |bytes, done| {
            let mut s = sh.lock();
            // Un ancien total reste affiche tant que le nouveau n'est pas complet.
            if done || !s.known.get(&dir).is_some_and(|k| k.done) {
                s.known.insert(dir.clone(), Known { bytes, done, at: Instant::now(), stale: false });
            }
            drop(s);
            ctx.request_repaint();
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| measure(&dir, &cancel, |n| put(n, false))));
        // Un echec inattendu vaut « 0 » plutot qu'une relance sans fin.
        match r {
            Ok(None) => {}
            Ok(Some(n)) => put(n, true),
            Err(_) => put(0, true),
        }
        let mut s = sh.lock();
        s.running.remove(&dir);
        if s.todo.is_empty() && s.running.is_empty() {
            sh.drained.store(true, Relaxed);
            ctx.request_repaint();
        }
    }
}

/// Somme des tailles de fichiers, sans suivre les liens. None si annule.
pub fn measure(root: &Path, cancel: &Cancel, mut progress: impl FnMut(u64)) -> Option<u64> {
    let (mut sum, mut last) = (0u64, Instant::now());
    let mut todo = vec![root.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if cancel.is() {
                return None;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.file_attributes() & 0x10 == 0 {
                sum = sum.saturating_add(m.file_size());
            } else if m.file_attributes() & A_REPARSE == 0 {
                todo.push(e.path());
            }
        }
        if last.elapsed() > Duration::from_millis(400) {
            last = Instant::now();
            progress(sum);
        }
    }
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measures_and_cancels() {
        let d = std::env::temp_dir().join(format!("exprs-taille-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a\\b")).unwrap();
        std::fs::write(d.join("x"), [0; 1000]).unwrap();
        std::fs::write(d.join("a\\b\\y"), [0; 234]).unwrap();
        assert_eq!(measure(&d, &Cancel::default(), |_| {}), Some(1234));
        let c = Cancel::default();
        c.cancel();
        assert_eq!(measure(&d, &c, |_| {}), None);
        let mut s = Sizes::new(&Default::default());
        assert_eq!(s.get(&d), None);
        let t = Instant::now();
        while s.get(&d) != Some((1234, true)) {
            assert!(t.elapsed().as_secs() < 10);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.table().get(&d), Some(&1234));
        assert_eq!(s.get(Path::new(r"\\serveur\partage")), None);
        std::fs::remove_dir_all(d).unwrap();
    }
}
