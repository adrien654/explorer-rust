//! Reglages et session, enregistres dans %LOCALAPPDATA%\ExplorerRs\state.json.
use crate::fs::Spec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pane {
    None,
    Details,
    Preview,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub show_hidden: bool,
    pub show_ext: bool,
    pub compact: bool,
    pub checkboxes: bool,
    pub nav_pane: bool,
    pub pane: Pane,
    pub nav_width: f32,
    pub pane_width: f32,
    /// Largeurs Nom, Modifie le, Type, Taille, Dossier.
    pub columns: [f32; 5],
    pub window: Option<(f32, f32)>,
    pub maximized: bool,
    pub views: BTreeMap<String, Spec>,
    pub tabs: Vec<String>,
    pub active: usize,
    /// Identifiant de theme ; inconnu = celui de Windows.
    pub skin: String,
    /// Traiter « .nom » comme masque.
    pub hide_dots: bool,
    /// Dossiers depliables dans la liste Details.
    pub tree: bool,
    /// Rechercher pendant la saisie.
    pub instant: bool,
    pub folder_sizes: bool,
    pub dual: bool,
    /// Part du volet de gauche.
    pub split: f32,
}

impl Default for Settings {
    fn default() -> Self {
        const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
        let reg = crate::shell::util::reg_dword;
        Settings {
            // Premier lancement : on reprend les choix faits dans l'Explorateur.
            show_hidden: reg(ADV, "Hidden") == Some(1),
            show_ext: reg(ADV, "HideFileExt") == Some(0),
            compact: reg(ADV, "UseCompactMode") == Some(1),
            checkboxes: false,
            nav_pane: true,
            pane: Pane::None,
            nav_width: 200.0,
            pane_width: 300.0,
            columns: [257.0, 144.0, 120.0, 80.0, 260.0],
            window: None,
            maximized: false,
            views: BTreeMap::new(),
            tabs: vec![],
            active: 0,
            skin: "windows".into(),
            hide_dots: false,
            tree: false,
            instant: true,
            folder_sizes: false,
            dual: false,
            split: 0.5,
        }
    }
}

const MAX_VIEWS: usize = 500;

fn path() -> std::path::PathBuf {
    crate::log::data_dir().join("state.json")
}

impl Settings {
    /// Un fichier absent ou abime est remplace par la copie precedente, sinon
    /// par les valeurs par defaut.
    pub fn load() -> Self {
        Self::load_from(&path())
    }

    fn load_from(p: &Path) -> Self {
        let read = |p: &Path| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok());
        read(p).or_else(|| read(&p.with_extension("bak"))).unwrap_or_default().sane()
    }

    fn sane(mut self) -> Self {
        let fix = |v: &mut f32, lo: f32, hi: f32, d: f32| *v = if v.is_finite() { v.clamp(lo, hi) } else { d };
        fix(&mut self.nav_width, 100.0, 600.0, 200.0);
        fix(&mut self.pane_width, 200.0, 800.0, 300.0);
        fix(&mut self.split, 0.15, 0.85, 0.5);
        self.columns.iter_mut().for_each(|c| fix(c, 40.0, 2000.0, 140.0));
        if let Some((w, h)) = &mut self.window {
            fix(w, 500.0, 8000.0, 1127.0);
            fix(h, 350.0, 8000.0, 640.0);
        }
        self.tabs.truncate(100);
        while self.views.len() > MAX_VIEWS {
            self.views.pop_first();
        }
        self
    }

    pub fn save(&self) {
        self.save_to(&path());
    }

    /// Ecriture atomique : une coupure ne laisse jamais un fichier tronque.
    fn save_to(&self, p: &Path) {
        // Deux enregistrements simultanes ecriraient le meme fichier provisoire.
        static ONE: Mutex<()> = Mutex::new(());
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let Ok(b) = serde_json::to_vec_pretty(self) else { return };
        // Sur le disque avant de prendre le nom definitif, sinon une coupure de
        // courant peut laisser un fichier rempli de zeros.
        let write = || {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&b)?;
            f.sync_all()
        };
        if write().is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        // Ne jamais remplacer une bonne copie par un fichier abime.
        if std::fs::read(p).is_ok_and(|b| serde_json::from_slice::<Settings>(&b).is_ok()) {
            let _ = std::fs::copy(p, p.with_extension("bak"));
        }
        if std::fs::rename(&tmp, p).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn damaged_file_falls_back_to_the_previous_one() {
        let d = std::env::temp_dir().join(format!("exprs-reglages-{}", std::process::id()));
        let p = d.join("state.json");
        for nav in [300.0, 400.0] {
            Settings { nav_width: nav, ..Default::default() }.save_to(&p);
        }
        assert_eq!(Settings::load_from(&p).nav_width, 400.0);
        std::fs::write(&p, [0; 900]).unwrap();
        assert_eq!(Settings::load_from(&p).nav_width, 300.0);
        // Un enregistrement par-dessus garde la bonne copie.
        Settings { nav_width: 500.0, ..Default::default() }.save_to(&p);
        std::fs::write(&p, "{").unwrap();
        assert_eq!(Settings::load_from(&p).nav_width, 300.0);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "fichier provisoire oublie");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn tolerates_partial_or_absurd_files() {
        let s: Settings = serde_json::from_str(r#"{"nav_width": 1e30, "window": [1,1], "inconnu": 3}"#).unwrap();
        let s = s.sane();
        assert_eq!(s.nav_width, 600.0);
        assert_eq!(s.window, Some((500.0, 350.0)));
        assert!(serde_json::from_str::<Settings>("{\"nav_width\":").is_err());
    }
}
