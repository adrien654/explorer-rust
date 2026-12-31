//! Emplacements affichables et fil d'Ariane.
use crate::shell::util::KnownDirs;
use std::path::{Component, Path, PathBuf, Prefix};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Loc {
    Home,
    Gallery,
    ThisPc,
    Network,
    Dir(PathBuf),
}

pub const CLSID_HOME: &str = "shell:::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}";
pub const CLSID_GALLERY: &str = "shell:::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}";
pub const CLSID_PC: &str = "shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const CLSID_NETWORK: &str = "shell:::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
pub const CLSID_QUICK: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";

impl Loc {
    pub fn to_key(&self) -> String {
        match self {
            Loc::Home => "home:".into(),
            Loc::Gallery => "gallery:".into(),
            Loc::ThisPc => "pc:".into(),
            Loc::Network => "network:".into(),
            Loc::Dir(p) => p.to_string_lossy().into_owned(),
        }
    }

    pub fn from_key(s: &str) -> Loc {
        match s {
            "home:" => Loc::Home,
            "gallery:" => Loc::Gallery,
            "pc:" => Loc::ThisPc,
            "network:" => Loc::Network,
            p => Loc::Dir(PathBuf::from(p)),
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        match self {
            Loc::Dir(p) => Some(p),
            _ => None,
        }
    }

    /// Chemin a demander au Shell pour l'icone.
    pub fn icon_path(&self) -> String {
        match self {
            Loc::Home => CLSID_HOME.into(),
            Loc::Gallery => CLSID_GALLERY.into(),
            Loc::ThisPc => CLSID_PC.into(),
            Loc::Network => CLSID_NETWORK.into(),
            Loc::Dir(p) => p.to_string_lossy().into_owned(),
        }
    }

    pub fn parent(&self) -> Option<Loc> {
        match self {
            Loc::Dir(p) => match p.parent() {
                Some(q) if !q.as_os_str().is_empty() => Some(Loc::Dir(q.into())),
                _ if is_unc(p) => Some(Loc::Network),
                _ => Some(Loc::ThisPc),
            },
            _ => None,
        }
    }

    pub fn title(&self, k: &KnownDirs, drive_name: impl Fn(&str) -> Option<String>) -> String {
        match self {
            Loc::Home => "Accueil".into(),
            Loc::Gallery => "Galerie".into(),
            Loc::ThisPc => "Ce PC".into(),
            Loc::Network => "Réseau".into(),
            Loc::Dir(p) => {
                if let Some((n, _)) = k.list.iter().find(|(_, q)| same_path(p, q)) {
                    return (*n).into();
                }
                match p.file_name() {
                    Some(n) => n.to_string_lossy().into_owned(),
                    None => {
                        let s = p.to_string_lossy();
                        drive_name(&s).unwrap_or_else(|| s.trim_end_matches('\\').into())
                    }
                }
            }
        }
    }

    /// Segments (libelle, cible) de la barre d'adresses.
    pub fn crumbs(&self, k: &KnownDirs, drive_name: impl Fn(&str) -> Option<String> + Copy) -> Vec<(String, Loc)> {
        let Loc::Dir(p) = self else {
            return vec![(self.title(k, drive_name), self.clone())];
        };
        let mut chain: Vec<PathBuf> = Vec::new();
        let mut root = Some(Loc::ThisPc);
        let mut cur = Some(p.as_path());
        while let Some(c) = cur.filter(|c| !c.as_os_str().is_empty()) {
            chain.push(c.into());
            let known = k.list.iter().any(|(_, q)| same_path(c, q)) || k.onedrive.as_deref().is_some_and(|o| same_path(c, o));
            if known {
                root = None;
                break;
            }
            cur = c.parent();
        }
        if root.is_some() && is_unc(p) {
            root = Some(Loc::Network);
        }
        let mut v: Vec<(String, Loc)> = root.map(|r| (r.title(k, drive_name), r)).into_iter().collect();
        v.extend(chain.into_iter().rev().map(|c| {
            let l = Loc::Dir(c);
            (l.title(k, drive_name), l)
        }));
        v
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    n(a) == n(b)
}

/// `p` est-il `base` ou situe dessous ?
pub fn is_inside(p: &Path, base: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase() + "\\";
    n(p).starts_with(&n(base))
}

fn is_unc(p: &Path) -> bool {
    matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
        || p.to_string_lossy().starts_with("\\\\")
}

/// Meme volume ? Decide entre deplacer et copier lors d'un glisser.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    let r = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    r(a) == r(b)
}

pub enum Typed {
    Loc(Loc),
    /// Programme a lancer dans le dossier courant (cmd, powershell, wt).
    Program(String),
    Url(String),
}

/// Interprete une saisie de la barre d'adresses.
pub fn parse_typed(s: &str, cur: &Loc, k: &KnownDirs) -> Option<Typed> {
    let s = s.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    let low = s.to_lowercase();
    match low.as_str() {
        "accueil" => return Some(Typed::Loc(Loc::Home)),
        "galerie" => return Some(Typed::Loc(Loc::Gallery)),
        "ce pc" => return Some(Typed::Loc(Loc::ThisPc)),
        "réseau" | "reseau" => return Some(Typed::Loc(Loc::Network)),
        "cmd" | "powershell" | "pwsh" | "wt" => return Some(Typed::Program(low)),
        _ => {}
    }
    if low.starts_with("http://") || low.starts_with("https://") {
        return Some(Typed::Url(s.into()));
    }
    if let Some((_, p)) = k.list.iter().find(|(n, _)| n.to_lowercase() == low) {
        return Some(Typed::Loc(Loc::Dir(p.clone())));
    }
    let mut e = crate::shell::util::expand_env(s).replace('/', "\\");
    if let Some(rest) = e.strip_prefix("file:\\\\\\") {
        e = rest.into();
    }
    if let Some(h) = &k.home
        && (e == "~" || e.starts_with("~\\"))
    {
        e = format!("{}{}", h.display(), &e[1..]);
    }
    // « C: » seul designerait le dossier courant du lecteur, pas sa racine.
    if e.len() == 2 && e.ends_with(':') {
        e.push('\\');
    }
    let mut p = PathBuf::from(&e);
    if !p.is_absolute() {
        p = cur.dir()?.join(p);
    }
    Some(Typed::Loc(Loc::Dir(normalize(&p))))
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn k() -> KnownDirs {
        KnownDirs { list: vec![("Documents", "C:\\Users\\a\\Documents".into())], home: Some("C:\\Users\\a".into()), ..Default::default() }
    }
    fn dir(s: &str) -> Option<String> {
        match parse_typed(s, &Loc::Dir("C:\\base".into()), &k()) {
            Some(Typed::Loc(l)) => Some(l.to_key()),
            _ => None,
        }
    }

    #[test]
    fn crumbs_like_explorer() {
        let c = |p: &str| Loc::Dir(p.into()).crumbs(&k(), |_| Some("Disque local (C:)".into())).into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(c("C:\\Users\\a\\Documents\\.Projets\\explorer"), ["Documents", ".Projets", "explorer"]);
        assert_eq!(c("C:\\Windows"), ["Ce PC", "Disque local (C:)", "Windows"]);
        assert_eq!(c("\\\\srv\\part\\x")[0], "Réseau");
    }

    #[test]
    fn typed() {
        assert_eq!(dir("c:").as_deref(), Some("c:\\"));
        assert_eq!(dir(" \"C:/Win dows\" ").as_deref(), Some("C:\\Win dows"));
        assert_eq!(dir("sous\\..\\autre").as_deref(), Some("C:\\base\\autre"));
        assert_eq!(dir("~\\x").as_deref(), Some("C:\\Users\\a\\x"));
        assert_eq!(dir("documents").as_deref(), Some("C:\\Users\\a\\Documents"));
        assert_eq!(dir("   "), None);
        assert!(matches!(parse_typed("CMD", &Loc::Home, &k()), Some(Typed::Program(_))));
        assert!(parse_typed("relatif", &Loc::Home, &k()).is_none());
    }

    #[test]
    fn parents() {
        assert_eq!(Loc::Dir("C:\\a".into()).parent(), Some(Loc::Dir("C:\\".into())));
        assert_eq!(Loc::Dir("C:\\".into()).parent(), Some(Loc::ThisPc));
        assert_eq!(Loc::ThisPc.parent(), None);
    }

    #[test]
    fn containment() {
        assert!(is_inside(Path::new("C:\\A\\b"), Path::new("c:\\a")));
        assert!(!is_inside(Path::new("C:\\Abc"), Path::new("C:\\A")));
    }
}
