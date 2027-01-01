//! Lecture des dossiers, tri, groupes, recherche et surveillance.
//! Rien ici ne doit etre appele depuis le fil d'affichage sur un vrai disque.
use crate::shell::util::*;
use serde::{Deserialize, Serialize};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const A_HIDDEN: u32 = 0x2;
pub const A_SYSTEM: u32 = 0x4;
pub const A_READONLY: u32 = 0x1;
pub const A_REPARSE: u32 = 0x400;
pub const A_OFFLINE: u32 = 0x1000;
pub const A_RECALL: u32 = 0x0040_0000 | 0x0004_0000;

#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub attrs: u32,
    /// (total, libre) pour un lecteur.
    pub drive: Option<(u64, u64)>,
    /// Groupe impose (Accueil) : 1 = acces rapide, 2 = recents.
    pub section: u8,
    /// Dossier deplie qui contient cet element (indice), et son niveau.
    pub parent: Option<u32>,
    pub depth: u8,
}

impl Entry {
    /// Convention Unix : « .git », « .config »...
    pub fn is_dot(&self) -> bool {
        self.name.len() > 1 && self.name.starts_with('.')
    }
    pub fn ext(&self) -> &str {
        if self.is_dir {
            return "";
        }
        match self.name.rfind('.') {
            Some(i) if i + 1 < self.name.len() => &self.name[i + 1..],
            _ => "",
        }
    }
    pub fn from_meta(path: PathBuf, name: String, m: &std::fs::Metadata) -> Self {
        Entry {
            name,
            is_dir: m.file_attributes() & 0x10 != 0,
            size: m.file_size(),
            modified: m.last_write_time(),
            created: m.creation_time(),
            attrs: m.file_attributes(),
            path,
            ..Default::default()
        }
    }
    /// Un fichier OneDrive « en ligne » serait telecharge si on le lisait.
    pub fn is_cloud_only(&self) -> bool {
        self.attrs & (A_OFFLINE | A_RECALL) != 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Mode {
    Huge,
    Large,
    Medium,
    Small,
    List,
    Details,
    Tiles,
    Content,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Key {
    Name,
    Modified,
    Type,
    Size,
    Created,
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Spec {
    pub mode: Mode,
    pub sort: Key,
    pub desc: bool,
    pub group: Key,
}

impl Default for Spec {
    fn default() -> Self {
        Spec { mode: Mode::Details, sort: Key::Name, desc: false, group: Key::None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub title: String,
    pub start: usize,
    pub end: usize,
}

/// Ordre d'affichage, calcule hors du fil d'affichage pour les gros dossiers.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub order: Vec<u32>,
    pub groups: Vec<Group>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Filter {
    pub hidden: bool,
    pub system: bool,
    /// Traiter « .nom » comme un element masque.
    pub dots: bool,
}

impl Filter {
    pub fn shows(&self, x: &Entry) -> bool {
        match (x.attrs & A_HIDDEN != 0, x.attrs & A_SYSTEM != 0) {
            (true, true) => self.hidden && self.system,
            (true, false) => self.hidden,
            _ => self.hidden || !(self.dots && x.section == 0 && x.is_dot()),
        }
    }
}

pub fn compute_view(e: &[Entry], spec: Spec, f: Filter, types: &(dyn Fn(&Entry) -> String + Sync)) -> View {
    let ids: Vec<u32> = (0..e.len() as u32).filter(|i| f.shows(&e[*i as usize])).collect();
    let now = now_filetime();
    // Cles calculees une seule fois ; toutes sont totalement ordonnees.
    struct K {
        group: (u32, String),
        file: bool,
        num: u64,
        text: Vec<u8>,
        name: Vec<u8>,
        id: u32,
    }
    let sectioned = e.iter().any(|x| x.section != 0);
    let key = |id: u32| {
            let x = &e[id as usize];
            let (num, text) = match spec.sort {
                Key::Modified => (x.modified, vec![]),
                Key::Created => (x.created, vec![]),
                Key::Size => (x.drive.map_or(x.size, |d| d.0), vec![]),
                Key::Type => (0, sort_key(&types(x))),
                Key::Name | Key::None => (0, vec![]),
            };
            let group = if x.parent.is_some() { (0, String::new()) } else if sectioned { (x.section as u32, String::new()) } else { group_of(x, spec.group, now, types) };
            K { group, file: !x.is_dir, num, text, name: sort_key(&x.name), id }
    };
    // Gros dossier : les cles, de loin le plus long, se calculent a plusieurs.
    let mut keys: Vec<K> = if ids.len() < 4000 {
        ids.into_iter().map(key).collect()
    } else {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 6);
        std::thread::scope(|s| {
            let key = &key;
            let run = |c: &[u32]| c.iter().map(|i| key(*i)).collect::<Vec<K>>();
            let jobs: Vec<_> = ids.chunks(ids.len().div_ceil(n)).map(|c| (c, std::thread::Builder::new().spawn_scoped(s, move || run(c)).ok())).collect();
            jobs.into_iter().flat_map(|(c, h)| h.and_then(|h| h.join().ok()).unwrap_or_else(|| run(c))).collect()
        })
    };
    if sectioned {
        // Accueil : l'ordre du Shell fait foi (epingles, puis recents).
        keys.sort_by(|a, b| a.group.cmp(&b.group).then(a.id.cmp(&b.id)));
    } else {
        keys.sort_by(|a, b| {
            let c = a.num.cmp(&b.num).then_with(|| a.text.cmp(&b.text)).then_with(|| a.name.cmp(&b.name));
            a.group.cmp(&b.group).then(a.file.cmp(&b.file)).then(if spec.desc { c.reverse() } else { c }).then(a.id.cmp(&b.id))
        });
    }
    let (kids, keys): (Vec<K>, Vec<K>) = keys.into_iter().partition(|k| e[k.id as usize].parent.is_some());
    let mut v = View { order: keys.iter().map(|k| k.id).collect(), groups: vec![] };
    if e.iter().any(|x| x.drive.is_some()) {
        v.groups.push(Group { title: "Périphériques et lecteurs".into(), start: 0, end: v.order.len() });
    } else if spec.group != Key::None || sectioned {
        for (i, k) in keys.iter().enumerate() {
            let title = if sectioned { if k.group.0 == 1 { "Accès rapide" } else { "Récent" } } else { &k.group.1 };
            match v.groups.last_mut() {
                Some(g) if g.title == title => g.end = i + 1,
                _ => v.groups.push(Group { title: title.into(), start: i, end: i + 1 }),
            }
        }
    }
    if kids.is_empty() { v } else { unfold(v, kids.iter().map(|k| (e[k.id as usize].parent.unwrap_or(0), k.id))) }
}

/// Insere sous chaque dossier deplie son contenu, deja trie.
fn unfold(v: View, kids: impl Iterator<Item = (u32, u32)>) -> View {
    let mut under = std::collections::HashMap::<u32, Vec<u32>>::new();
    kids.for_each(|(p, k)| under.entry(p).or_default().push(k));
    let (mut order, mut at, mut todo) = (vec![], vec![], vec![]);
    for r in &v.order {
        at.push(order.len());
        todo.push(*r);
        while let Some(i) = todo.pop() {
            order.push(i);
            // Chaque liste ne sert qu'une fois : aucune boucle possible.
            todo.extend(under.remove(&i).unwrap_or_default().into_iter().rev());
        }
    }
    at.push(order.len());
    let groups = v.groups.into_iter().map(|g| Group { start: at[g.start], end: at[g.end], ..g }).collect();
    View { order, groups }
}

/// Ajoute a la suite le contenu des dossiers deplies.
pub fn graft(v: &mut Vec<Entry>, open: &std::collections::HashSet<PathBuf>, cancel: &Cancel) {
    let mut i = 0;
    while i < v.len() && v.len() < 200_000 && !cancel.is() {
        if v[i].is_dir && v[i].depth < 60 && open.contains(&v[i].path) {
            let depth = v[i].depth + 1;
            let kids = list_dir(&v[i].path, cancel, |_| {}).unwrap_or_default();
            v.extend(kids.into_iter().map(|k| Entry { parent: Some(i as u32), depth, ..k }));
        }
        i += 1;
    }
}

fn days(ft: u64) -> Option<i64> {
    let (y, m, d) = ymd(ft)?;
    // Nombre de jours civils (algorithme de Howard Hinnant).
    let (y, m, d) = (y as i64 - (m <= 2) as i64, m as i64, d as i64);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    Some(era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468)
}

const MONTHS: [&str; 12] =
    ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];

fn group_of(x: &Entry, by: Key, now: u64, types: &(dyn Fn(&Entry) -> String + Sync)) -> (u32, String) {
    let g = |n: u32, s: &str| (n, s.to_string());
    match by {
        Key::None => (0, String::new()),
        Key::Type => (!x.is_dir as u32, types(x)),
        Key::Name => match x.name.chars().next().map(fold) {
            Some('0'..='9') => g(1, "0 - 9"),
            Some('a'..='h') => g(2, "A - H"),
            Some('i'..='p') => g(3, "I - P"),
            Some('q'..='z') => g(4, "Q - Z"),
            _ => g(0, "Autre"),
        },
        Key::Size => match x.size {
            _ if x.is_dir => g(0, "Non spécifié"),
            0 => g(1, "Vide (0 Ko)"),
            s if s < 16 << 10 => g(2, "Minuscule (0 - 16 Ko)"),
            s if s < 1 << 20 => g(3, "Petit (16 Ko - 1 Mo)"),
            s if s < 128 << 20 => g(4, "Moyen (1 - 128 Mo)"),
            s if s < 1 << 30 => g(5, "Grand (128 Mo - 1 Go)"),
            s if s < 4 << 30 => g(6, "Très grand (1 - 4 Go)"),
            _ => g(7, "Gigantesque (> 4 Go)"),
        },
        Key::Modified | Key::Created => {
            let ft = if by == Key::Modified { x.modified } else { x.created };
            let (Some(d), Some(t)) = (days(ft), days(now)) else { return g(99, "Non spécifié") };
            // 1970-01-01 etait un jeudi : lundi = 0.
            let monday = t - (t + 3).rem_euclid(7);
            let (Some((dy, dm, _)), Some((ny, nm, _))) = (ymd(ft), ymd(now)) else { return g(99, "Non spécifié") };
            if d > t {
                g(0, "À venir")
            } else if d == t {
                g(1, "Aujourd'hui")
            } else if d == t - 1 {
                g(2, "Hier")
            } else if d >= monday {
                g(3, "Plus tôt cette semaine")
            } else if d >= monday - 7 {
                g(4, "La semaine dernière")
            } else if (dy, dm) == (ny, nm) {
                g(5, "Plus tôt ce mois-ci")
            } else if (dy * 12 + dm as i32) + 1 == ny * 12 + nm as i32 {
                g(6, "Le mois dernier")
            } else if dy == ny {
                g(7, "Plus tôt cette année")
            } else {
                g(8, "Il y a longtemps")
            }
        }
    }
}

/// « decembre 2026 », pour la Galerie.
pub fn month_title(ft: u64) -> String {
    ymd(ft).map(|(y, m, _)| format!("{} {y}", MONTHS[(m as usize).clamp(1, 12) - 1])).unwrap_or_default()
}

/// Minuscule sans accent, pour comparer des lettres.
pub fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'à' | 'â' | 'ä' | 'á' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' | 'í' | 'ì' => 'i',
        'ô' | 'ö' | 'ó' | 'ò' | 'õ' => 'o',
        'û' | 'ü' | 'ú' | 'ù' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c => c,
    }
}

pub fn group_by_month(e: &[Entry]) -> View {
    let mut order: Vec<u32> = (0..e.len() as u32).collect();
    order.sort_by_key(|i| (std::cmp::Reverse(e[*i as usize].modified), *i));
    let mut v = View { order, groups: vec![] };
    for (i, id) in v.order.iter().enumerate() {
        let t = month_title(e[*id as usize].modified);
        match v.groups.last_mut() {
            Some(g) if g.title == t => g.end = i + 1,
            _ => v.groups.push(Group { title: t, start: i, end: i + 1 }),
        }
    }
    v
}

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Liste un dossier. `partial` recoit des etats intermediaires de plus en plus
/// espaces quand la lecture traine (dossier enorme, reseau lent).
pub fn list_dir(dir: &Path, cancel: &Cancel, mut partial: impl FnMut(&[Entry])) -> std::io::Result<Vec<Entry>> {
    let mut v = Vec::new();
    let start = Instant::now();
    let mut next = Duration::from_millis(90);
    for e in std::fs::read_dir(dir)? {
        if cancel.is() {
            break;
        }
        // Une entree illisible n'empeche pas d'afficher les autres.
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        match e.metadata() {
            Ok(m) => v.push(Entry::from_meta(e.path(), name, &m)),
            Err(_) => v.push(Entry { name, path: e.path(), ..Default::default() }),
        }
        if v.len() % 512 == 0 && start.elapsed() > next {
            partial(&v);
            next = start.elapsed() * 3;
        }
    }
    Ok(v)
}

/// Correspondance de recherche : sous-chaine, ou motif avec * et ?.
pub struct Pattern {
    p: Vec<char>,
    wild: bool,
}
impl Pattern {
    pub fn new(s: &str) -> Self {
        let p: Vec<char> = s.trim().chars().map(fold).collect();
        let wild = p.iter().any(|c| matches!(c, '*' | '?'));
        Pattern { p, wild }
    }
    pub fn matches(&self, name: &str) -> bool {
        let n: Vec<char> = name.chars().map(fold).collect();
        if !self.wild {
            return self.p.is_empty() || n.windows(self.p.len()).any(|w| w == self.p);
        }
        // Algorithme glouton lineaire, sans recursion.
        let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
        while i < n.len() {
            if j < self.p.len() && self.p[j] == '*' {
                star = Some(j);
                mark = i;
                j += 1;
            } else if j < self.p.len() && (self.p[j] == '?' || self.p[j] == n[i]) {
                i += 1;
                j += 1;
            } else if let Some(s) = star {
                j = s + 1;
                mark += 1;
                i = mark;
            } else {
                return false;
            }
        }
        self.p[j..].iter().all(|c| *c == '*')
    }
}

pub const MAX_RESULTS: usize = 50_000;

/// Parcours recursif a plusieurs fils, les dossiers proches d'abord.
/// Les jonctions ne sont pas suivies (boucles).
pub fn walk(roots: Vec<PathBuf>, cancel: &Cancel, show: Filter, keep: impl Fn(&Entry) -> bool + Sync, mut partial: impl FnMut(&[Entry])) -> Vec<Entry> {
    use std::sync::{Condvar, Mutex, PoisonError};
    struct Queue {
        dirs: std::collections::VecDeque<PathBuf>,
        busy: usize,
    }
    let q = Mutex::new(Queue { dirs: roots.into(), busy: 0 });
    let (more, full, out) = (Condvar::new(), AtomicBool::new(false), Mutex::new(Vec::<Entry>::new()));
    let stop = || cancel.is() || full.load(Ordering::Relaxed);
    let work = || {
        loop {
            let d = {
                let mut s = q.lock().unwrap_or_else(PoisonError::into_inner);
                loop {
                    if stop() {
                        return;
                    }
                    if let Some(d) = s.dirs.pop_front() {
                        s.busy += 1;
                        break d;
                    }
                    if s.busy == 0 {
                        return;
                    }
                    s = more.wait_timeout(s, Duration::from_millis(50)).unwrap_or_else(PoisonError::into_inner).0;
                }
            };
            let (mut found, mut subs) = (vec![], vec![]);
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                if stop() {
                    break;
                }
                let Ok(m) = e.metadata() else { continue };
                let x = Entry::from_meta(e.path(), e.file_name().to_string_lossy().into_owned(), &m);
                // Comme avant : un dossier systeme masque se parcourt si l'on montre les masques.
                if !(Filter { system: true, ..show }).shows(&x) {
                    continue;
                }
                if x.is_dir && x.attrs & A_REPARSE == 0 {
                    subs.push(x.path.clone());
                }
                if keep(&x) {
                    found.push(x);
                }
            }
            if !found.is_empty() {
                let mut o = out.lock().unwrap_or_else(PoisonError::into_inner);
                o.extend(found);
                full.fetch_or(o.len() >= MAX_RESULTS, Ordering::Relaxed);
            }
            let mut s = q.lock().unwrap_or_else(PoisonError::into_inner);
            s.dirs.extend(subs);
            s.busy -= 1;
            drop(s);
            more.notify_all();
        }
    };
    std::thread::scope(|s| {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8);
        let v: Vec<_> = (0..n).filter_map(|_| std::thread::Builder::new().spawn_scoped(s, &work).ok()).collect();
        if v.is_empty() {
            work();
        }
        // Resultats intermediaires vite, puis de plus en plus espaces.
        let (mut sent, mut pause, mut last) = (0, Duration::from_millis(60), Instant::now());
        while !v.iter().all(|h| h.is_finished()) {
            std::thread::sleep(Duration::from_millis(5));
            if last.elapsed() > pause && !cancel.is() {
                let now = {
                    let o = out.lock().unwrap_or_else(PoisonError::into_inner);
                    if o.len() > sent { o.clone() } else { vec![] }
                };
                if !now.is_empty() {
                    let t = Instant::now();
                    sent = now.len();
                    partial(&now);
                    pause = (pause * 2).min(Duration::from_secs(1)).max(t.elapsed() * 5);
                }
                last = Instant::now();
            }
        }
    });
    let mut o = out.into_inner().unwrap_or_else(PoisonError::into_inner);
    o.truncate(MAX_RESULTS);
    o
}

/// Previent `changed` quand le contenu direct du dossier bouge. Au retour, la
/// surveillance est en place ; `cancel` est leve si elle s'interrompt.
pub fn watch(dir: PathBuf, cancel: Cancel, changed: impl Fn() + Send + 'static) {
    use windows::Win32::Foundation::*;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Threading::WaitForSingleObject;
    struct Handle(HANDLE);
    unsafe impl Send for Handle {}
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { FindCloseChangeNotification(self.0) };
        }
    }
    let h = unsafe {
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        let Ok(h) = FindFirstChangeNotificationW(&windows::core::HSTRING::from(dir.as_os_str()), false, flags) else { return };
        Handle(h)
    };
    let _ = std::thread::Builder::new().spawn(move || unsafe {
        let h = h;
        while !cancel.is() {
            match WaitForSingleObject(h.0, 400) {
                WAIT_OBJECT_0 => {
                    // Une rafale de changements ne donne qu'une actualisation.
                    std::thread::sleep(Duration::from_millis(80));
                    if cancel.is() {
                        break;
                    }
                    if FindNextChangeNotification(h.0).is_err() {
                        cancel.cancel();
                        changed();
                        break;
                    }
                    changed();
                    std::thread::sleep(Duration::from_millis(250));
                }
                WAIT_TIMEOUT => {}
                _ => break,
            }
        }
    });
}

/// Premier nom libre : « Nouveau dossier », « Nouveau dossier (2) »...
pub fn unique_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while std::fs::symlink_metadata(&p).is_ok() {
        p = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    p
}

/// Message d'erreur si le nom est interdit par Windows.
pub fn check_name(n: &str) -> Result<(), &'static str> {
    if n.chars().any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 32) {
        return Err("Un nom de fichier ne peut pas contenir les caractères suivants : \\ / : * ? \" < > |");
    }
    if n.trim_end_matches(['.', ' ']).is_empty() {
        return Err("Vous devez entrer un nom de fichier.");
    }
    let stem = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|r| r.len() == 1 && matches!(r.as_bytes()[0], b'1'..=b'9'));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT") {
        return Err("Le nom de périphérique spécifié n'est pas valide.");
    }
    Ok(())
}

/// Colonne Taille : toujours en Ko, arrondi superieur.
pub fn size_kb(n: u64) -> String {
    format!("{} Ko", thousands(n.div_ceil(1024)))
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push('\u{a0}');
        }
        o.push(c);
    }
    o
}

/// Taille lisible sur trois chiffres : 1,46 Mo, 223 Go.
pub fn size_short(n: u64) -> String {
    const U: [&str; 7] = ["octets", "Ko", "Mo", "Go", "To", "Po", "Eo"];
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1000.0 && u < U.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    let dec = if u == 0 || v >= 100.0 { 0 } else if v >= 10.0 { 1 } else { 2 };
    // Windows tronque, il n'arrondit pas.
    let p = 10f64.powi(dec);
    format!("{:.*} {}", dec as usize, (v * p).floor() / p, U[u]).replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64, modified: u64) -> Entry {
        Entry { name: name.into(), path: name.into(), is_dir: dir, size, modified, ..Default::default() }
    }
    fn names(v: &View, e: &[Entry]) -> Vec<String> {
        v.order.iter().map(|i| e[*i as usize].name.clone()).collect()
    }
    const F: Filter = Filter { hidden: false, system: false, dots: false };
    fn ty(x: &Entry) -> String {
        x.ext().to_string()
    }

    #[test]
    fn folders_first_then_natural() {
        let v = [e("b10.txt", false, 1, 0), e("b9.txt", false, 5, 0), e("zdir", true, 0, 0), e("Adir", true, 0, 0)];
        assert_eq!(names(&compute_view(&v, Spec::default(), F, &ty), &v), ["Adir", "zdir", "b9.txt", "b10.txt"]);
        let s = Spec { sort: Key::Size, desc: true, ..Spec::default() };
        assert_eq!(names(&compute_view(&v, s, F, &ty), &v)[2..], ["b9.txt", "b10.txt"]);
    }

    /// Au-dela de 4000 elements, plusieurs fils calculent les cles.
    #[test]
    fn big_folders_sort_like_small_ones() {
        let v: Vec<_> = (0..9001u64).map(|i| e(&format!("f{}.txt", i * 7919 % 9001), i % 90 == 0, i % 13, 0)).collect();
        for sort in [Key::Name, Key::Size, Key::Type] {
            let w = compute_view(&v, Spec { sort, ..Spec::default() }, F, &ty);
            let rank = |i: &u32| {
                let x = &v[*i as usize];
                (!x.is_dir, if sort == Key::Size { x.size } else { 0 }, x.name[1..].trim_end_matches(".txt").parse::<u32>().unwrap())
            };
            assert_eq!(w.order.len(), v.len());
            assert!(w.order.windows(2).all(|p| rank(&p[0]) < rank(&p[1])));
        }
    }

    #[test]
    fn hides_hidden() {
        let mut v = [e("a", false, 0, 0), e("b", false, 0, 0), e("c", false, 0, 0)];
        v[1].attrs = A_HIDDEN;
        v[2].attrs = A_HIDDEN | A_SYSTEM;
        assert_eq!(compute_view(&v, Spec::default(), F, &ty).order.len(), 1);
        assert_eq!(compute_view(&v, Spec::default(), Filter { hidden: true, ..F }, &ty).order.len(), 2);
    }

    #[test]
    fn dot_files_count_as_hidden() {
        let v = [e(".git", true, 0, 0), e("a.b", false, 0, 0), e(".", false, 0, 0)];
        let n = |f| compute_view(&v, Spec::default(), f, &ty).order.len();
        assert_eq!(n(F), 3);
        assert_eq!(n(Filter { dots: true, ..F }), 2);
        assert_eq!(n(Filter { dots: true, hidden: true, ..F }), 3);
    }

    #[test]
    fn unfolded_folders_keep_their_content_below() {
        let mut v = vec![e("b", true, 0, 0), e("a", true, 0, 0), e("z.txt", false, 0, 0), e("b2", false, 0, 0), e("b1", true, 0, 0), e("prof", false, 0, 0)];
        for (i, p) in [(3, 0), (4, 0), (5, 4)] {
            v[i].parent = Some(p);
            v[i].depth = v[p as usize].depth + 1;
        }
        assert_eq!(names(&compute_view(&v, Spec::default(), F, &ty), &v), ["a", "b", "b1", "prof", "b2", "z.txt"]);
        let w = compute_view(&v, Spec { group: Key::Type, ..Spec::default() }, F, &|x| if x.is_dir { "Dossier".into() } else { "Fichier".into() });
        assert_eq!(w.groups.iter().map(|g| (g.start, g.end)).collect::<Vec<_>>(), [(0, 5), (5, 6)]);
        // Parent masque : son contenu disparait avec lui.
        v[0].attrs = A_HIDDEN;
        assert_eq!(compute_view(&v, Spec::default(), F, &ty).order.len(), 2);
    }

    #[test]
    fn parallel_walk_finds_everything_once() {
        let d = std::env::temp_dir().join(format!("exprs-walk-{}", std::process::id()));
        for i in 0..300 {
            let s = d.join(format!("{}/{}/{}", i % 5, i % 7, i % 11));
            std::fs::create_dir_all(&s).unwrap();
            std::fs::write(s.join(format!("f{i}.txt")), "").unwrap();
        }
        let r = walk(vec![d.clone()], &Cancel::default(), F, |e| !e.is_dir, |_| {});
        let s: std::collections::HashSet<_> = r.iter().map(|e| e.path.clone()).collect();
        assert_eq!((r.len(), s.len()), (300, 300));
        let c = Cancel::default();
        c.cancel();
        assert!(walk(vec![d.clone()], &c, F, |_| true, |_| {}).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn groups_cover_everything_in_order() {
        let now = now_filetime();
        let day = 864_000_000_000;
        let v: Vec<_> = (0..400).map(|i| e(&format!("f{i}"), i % 7 == 0, i * i * 9999, now - i * day)).collect();
        for g in [Key::Name, Key::Modified, Key::Size, Key::Type, Key::Created] {
            let w = compute_view(&v, Spec { group: g, ..Spec::default() }, F, &ty);
            assert_eq!(w.order.len(), 400);
            let mut at = 0;
            for g in &w.groups {
                assert_eq!(g.start, at);
                assert!(g.end > g.start);
                at = g.end;
            }
            assert_eq!(at, 400);
        }
        let w = compute_view(&v, Spec { group: Key::Modified, ..Spec::default() }, F, &ty);
        assert_eq!(w.groups[0].title, "Aujourd'hui");
        assert_eq!(w.groups[1].title, "Hier");
    }

    #[test]
    fn weird_dates_do_not_panic() {
        let v = [e("a", false, u64::MAX, u64::MAX), e("b", false, 0, 1), e("c", false, 0, 0)];
        for g in [Key::Modified, Key::Size] {
            compute_view(&v, Spec { group: g, sort: g, desc: true, ..Spec::default() }, F, &ty);
        }
        group_by_month(&v);
    }

    #[test]
    fn patterns() {
        let m = |p: &str, n: &str| Pattern::new(p).matches(n);
        assert!(m("ete", "Vacances Été.jpg"));
        assert!(m("*.rs", "main.RS"));
        assert!(!m("*.rs", "main.rs.bak"));
        assert!(m("m??n*", "main.rs"));
        assert!(!m("plus long que le nom", "x"));
        assert!(m("", "x"));
        assert!(!m(&"*a".repeat(40), &"b".repeat(5000)));
    }

    #[test]
    fn name_rules() {
        for bad in ["", " ", "..", "a:b", "a/b", "CON", "nul.txt", "com1", "lpt9.log", "x\n"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        for ok in ["a", ".gitignore", "COM10", "console", "été 💥.txt", "com0é"] {
            assert!(check_name(ok).is_ok(), "{ok:?}");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(size_kb(1), "1 Ko");
        assert_eq!(size_kb(0), "0 Ko");
        assert_eq!(size_kb(1_500_000), "1\u{a0}465 Ko");
        assert_eq!(size_short(239_529_508_864), "223 Go");
        assert_eq!(size_short(512), "512 octets");
        assert_eq!(size_short(1_536_000), "1,46 Mo");
        size_short(u64::MAX);
    }

    #[test]
    fn list_and_watch() {
        let d = std::env::temp_dir().join(format!("exprs-fs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), b"abc").unwrap();
        let v = list_dir(&d, &Cancel::default(), |_| {}).unwrap();
        assert_eq!((v.len(), v[0].size), (1, 3));
        assert_eq!(unique_name(&d, "a", ".txt").file_name().unwrap(), "a (2).txt");
        let (tx, rx) = std::sync::mpsc::channel();
        let c = Cancel::default();
        watch(d.clone(), c.clone(), move || {
            let _ = tx.send(());
        });
        // Aucune attente : au retour de `watch`, rien ne doit plus echapper.
        std::fs::write(d.join("b.txt"), b"x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(!c.is());
        c.cancel();
        assert!(list_dir(&d.join("absent"), &Cancel::default(), |_| {}).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
