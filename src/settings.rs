//! Reglages et session, enregistres dans %LOCALAPPDATA%\ExplorerRs\state.json.
use crate::fs::Spec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    /// Un fichier absent ou abime donne simplement les valeurs par defaut.
    pub fn load() -> Self {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok()).unwrap_or_default().sane()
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

    /// Ecriture atomique : une coupure ne laisse jamais un fichier tronque.
    pub fn save(&self) {
        let p = path();
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(self)
            && std::fs::write(&tmp, b).is_ok()
            && std::fs::rename(&tmp, &p).is_err()
        {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tolerates_partial_or_absurd_files() {
        let s: Settings = serde_json::from_str(r#"{"nav_width": 1e30, "window": [1,1], "inconnu": 3}"#).unwrap();
        let s = s.sane();
        assert_eq!(s.nav_width, 600.0);
        assert_eq!(s.window, Some((500.0, 350.0)));
        assert!(serde_json::from_str::<Settings>("{\"nav_width\":").is_err());
    }
}
