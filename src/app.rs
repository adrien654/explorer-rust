//! Etat de l'application. Le fil d'affichage ne fait que lire cet etat et
//! emettre des `Act` ; tout travail lent part sur un fil et revient en `Ev`.
use crate::fs::{self, Key, *};
use crate::icons::{Icons, type_name};
use crate::loc::{self, *};
use crate::settings::{Pane, Settings};
use crate::sizes::Sizes;
use crate::shell::host::{FRAME, Resilient};
use crate::shell::ops::{Op, OpResult, run_isolated};
use crate::shell::proto::{Req, ShellItem};
use crate::shell::util::{DriveInfo, KnownDirs, drives};
use crate::shell::{assoc, chrome, clipboard, dragout};
use crate::ui::layout::Layout;
use crate::ui::menu::*;
use crate::ui::theme::{self, Ic, Theme, gl};
use crate::update::{self, Update};
use eframe::egui::{self, *};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum Act {
    Nop,
    Go(Loc),
    Tab(Loc),
    CloseTab(u64),
    CloseOthers(u64),
    Select(u64),
    Back,
    Forward,
    Hist(usize),
    Up,
    Refresh,
    Open,
    OpenTabs,
    OpenWith,
    Window(Option<Loc>),
    Cut,
    Copy,
    Paste(Option<PathBuf>),
    CopyPath,
    Rename,
    Delete,
    DeleteForever,
    Undo,
    NewFolder,
    NewText,
    Zip,
    Unzip,
    Props,
    Share,
    Verb(PathBuf, &'static str),
    Terminal,
    Classic(Pos2),
    Sort(Key),
    Desc(bool),
    Group(Key),
    View(Mode),
    TogglePane(Pane),
    Hidden,
    Ext,
    Compact,
    Checkboxes,
    NavPane,
    Settings,
    Skin(&'static str),
    Set(Opt),
    /// Devenir (ou non) l'explorateur par defaut.
    Default,
    /// Chercher une nouvelle version, ou installer celle qui est trouvee.
    Update,
    /// Deplier ou replier un dossier de la liste.
    Expand(PathBuf),
    OtherPane,
    /// Copier (vrai) ou deplacer la selection vers l'autre volet.
    ToOther(bool),
    All,
    NoSel,
    Invert,
    EditAddress,
    FocusSearch,
    Drop { paths: Vec<PathBuf>, dest: PathBuf, copy: bool },
    /// Panique volontaire, pour tester la recuperation.
    #[cfg(feature = "uitest")]
    Panic,
}

/// Fonctions a activer dans les parametres.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Opt {
    Dots,
    Tree,
    Instant,
    Sizes,
    Dual,
}

pub enum Ev {
    Listed { tab: u64, job: u64, entries: Arc<Vec<Entry>>, view: Arc<View>, fin: bool },
    Failed { tab: u64, job: u64, msg: String },
    /// Le dossier affiche a disparu : on remonte au parent existant.
    /// (ou l'adresse est un fichier : on montre son dossier).
    Gone { tab: u64, job: u64, to: Loc, pick: Vec<PathBuf> },
    Viewed { tab: u64, job: u64, view: Arc<View> },
    Changed { tab: u64, watch: u64 },
    Kids { key: String, kids: Vec<Node> },
    Quick(Vec<ShellItem>),
    Drives(Vec<DriveInfo>),
    Op { tab: u64, what: What, r: OpResult },
    Clip { files: Vec<String>, cut: bool, dest: PathBuf },
    Preview { path: PathBuf, text: Option<String> },
    Toast(String),
    Update(Update),
    /// Nouvelle version en place : on repart avec elle.
    Updated,
    Crumbs { pos: Pos2, items: Vec<Loc> },
    NavigateTo(Loc),
}

/// Origine d'une operation, pour l'annulation et la selection du resultat.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Copy,
    Move,
    Rename,
    Delete,
    New,
    Undo,
    Open,
    Menu,
    Quiet,
    Pin,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub label: String,
    pub loc: Loc,
}

#[derive(Default)]
pub struct Branch {
    pub open: bool,
    pub kids: Option<Vec<Node>>,
}

#[derive(Clone)]
pub struct Hist {
    pub loc: Loc,
    pub scroll: Vec2,
    pub sel: Vec<PathBuf>,
}

pub enum Load {
    Loading(Instant),
    Ready,
    Failed(String),
}

pub struct Renaming {
    pub id: u32,
    pub text: String,
    pub started: bool,
    /// Autres elements selectionnes : renommes « nom (2) », « nom (3) »...
    pub others: Vec<u32>,
}

pub struct Tab {
    pub id: u64,
    pub loc: Loc,
    pub hist: Vec<Hist>,
    pub at: usize,
    pub entries: Arc<Vec<Entry>>,
    pub view: Arc<View>,
    pub state: Load,
    pub job: u64,
    pub view_job: u64,
    pub cancel: Cancel,
    pub watching: Cancel,
    pub spec: Spec,
    pub sel: HashSet<u32>,
    pub focus: Option<u32>,
    pub anchor: Option<u32>,
    pub scroll: Vec2,
    pub scroll_to: Option<Vec2>,
    pub reveal: Option<u32>,
    pub layout: Layout,
    pub collapsed: HashSet<String>,
    pub search: Option<String>,
    pub search_text: String,
    pub address: Option<String>,
    pub address_new: bool,
    pub rename: Option<Renaming>,
    /// A selectionner (et renommer) des que le dossier les contient.
    pub expect: Vec<PathBuf>,
    pub expect_rename: bool,
    pub band: Option<(Pos2, HashSet<u32>)>,
    /// Lecture en cours, son debut, puis la duree de la derniere.
    busy: bool,
    began: Instant,
    cost: Duration,
    /// Le contenu affiche est peut-etre perime : a relire quand on le voit.
    stale: bool,
    ready_at: Instant,
    /// Dossiers surveilles, et numero de cette surveillance.
    watched: Option<(PathBuf, HashSet<PathBuf>)>,
    watch: u64,
    /// Dossiers deplies dans la liste.
    pub open: HashSet<PathBuf>,
    /// Zone occupee a l'ecran lors de la derniere image.
    pub area: Rect,
}

impl Tab {
    fn settled(&mut self) {
        self.busy = false;
        self.cost = self.began.elapsed();
        self.ready_at = Instant::now();
    }
    pub fn order_pos(&self, id: u32) -> Option<usize> {
        self.view.order.iter().position(|x| *x == id)
    }
    pub fn entry(&self, id: u32) -> Option<&Entry> {
        self.entries.get(id as usize)
    }
    /// La selection, dans un ordre quelconque.
    pub fn chosen(&self) -> impl Iterator<Item = &Entry> {
        self.sel.iter().filter_map(|i| self.entry(*i))
    }
    pub fn selected(&self) -> Vec<&Entry> {
        let mut v: Vec<u32> = self.sel.iter().copied().collect();
        v.sort_unstable();
        v.into_iter().filter_map(|i| self.entry(i)).collect()
    }
    pub fn sel_paths(&self) -> Vec<PathBuf> {
        let s = self.selected();
        // Dossier deplie et choisi avec son contenu : le dossier suffit.
        let inside = |e: &Entry| {
            let mut p = e.parent;
            while let Some(i) = p {
                if self.sel.contains(&i) {
                    return true;
                }
                p = self.entry(i).and_then(|x| x.parent);
            }
            false
        };
        s.iter().filter(|e| !inside(e)).map(|e| e.path.clone()).collect()
    }
    /// Dossier ou l'on peut ecrire.
    pub fn dir(&self) -> Option<PathBuf> {
        if self.search.is_some() { None } else { self.loc.dir().map(Path::to_path_buf) }
    }
}

pub struct Drag {
    pub paths: Vec<PathBuf>,
    pub label: String,
    pub target: Option<(PathBuf, String)>,
}

/// Un dossier deja lu : y revenir l'affiche aussitot, puis le relit.
struct Recent {
    loc: Loc,
    spec: Spec,
    filter: Filter,
    entries: Arc<Vec<Entry>>,
    view: Arc<View>,
}

enum Undo {
    Pairs(Vec<(String, String)>),
    Trash(Vec<String>),
    Restore(Vec<String>),
}

pub struct Toast {
    pub text: String,
    pub until: f64,
}

pub struct App {
    pub ctx: egui::Context,
    pub t: Theme,
    pub set: Settings,
    saved: Settings,
    save_at: Option<Instant>,
    pub known: KnownDirs,
    pub icons: Icons,
    pub tabs: Vec<Tab>,
    pub active: usize,
    next: u64,
    tx: Sender<Ev>,
    rx: Receiver<Ev>,
    pub acts: Vec<Act>,
    pub menu: Option<Menu>,
    pub quick: Vec<ShellItem>,
    pub drives: Vec<DriveInfo>,
    pub tree: HashMap<String, Branch>,
    pub drag: Option<Drag>,
    pub cut: HashSet<PathBuf>,
    cut_seq: u32,
    pub toasts: Vec<Toast>,
    pub preview: Option<(PathBuf, Option<String>)>,
    undo: Vec<Undo>,
    misc: Arc<Mutex<Resilient>>,
    /// A part : un reseau muet ne doit pas retenir l'Accueil.
    net: Arc<Mutex<Resilient>>,
    /// Derniers dossiers quittes, du plus ancien au plus recent.
    recent: Vec<Recent>,
    exe: PathBuf,
    faults: Vec<Instant>,
    pub typed: (String, f64),
    release_pointer: bool,
    pub closing: bool,
    pub focus_search: bool,
    pub options: bool,
    pub is_default: bool,
    pub update: Update,
    pub system_dark: bool,
    pub sizes: Sizes,
    /// Lancement differe de la recherche pendant la saisie.
    pub search_due: Option<Instant>,
    /// Onglets affiches cote a cote, et celui qui a la main.
    pub panes: Option<([u64; 2], usize)>,
    last_focus_check: Instant,
    #[cfg(feature = "uitest")]
    script: crate::uitest::Script,
}

pub fn run(args: Vec<OsString>) -> i32 {
    let mut set = Settings::load();
    let updated = args.first().is_some_and(|a| a == "--updated");
    let restore = updated || args.first().is_some_and(|a| a == "--restore");
    let start: Vec<Loc> = if restore && !set.tabs.is_empty() {
        set.tabs.iter().map(|s| Loc::from_key(s)).collect()
    } else {
        set.active = 0;
        let v: Vec<Loc> = args.iter().filter(|a| *a != "--restore" && *a != "--updated").map(|a| start_loc(a)).collect();
        if v.is_empty() { vec![Loc::Home] } else { v }
    };
    use crate::shell::host::{Kind, start_early};
    // Un pour les icones, un pour l'acces rapide, un pour les types.
    start_early(&[Kind::Files, Kind::Files, Kind::Types]);
    let (w, h) = set.window.unwrap_or((1127.0, 640.0));
    let viewport = ViewportBuilder::default()
        .with_title("Explorateur de fichiers")
        .with_app_id("ExplorerRs")
        .with_inner_size([w, h])
        .with_min_inner_size([480.0, 320.0])
        .with_maximized(set.maximized)
        .with_drag_and_drop(true)
        .with_active(std::env::var_os("EXPLORER_RS_INACTIVE").is_none());
    let opts = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, dithering: false, ..Default::default() };
    let r = eframe::run_native("ExplorerRs", opts, Box::new(move |cc| Ok(Box::new(App::new(cc, set, start, restore, updated)))));
    match r {
        Ok(()) => {
            // Fenetre fermee : une compression ou une extraction va a son terme.
            let t = Instant::now();
            while PACKING.load(Relaxed) > 0 && t.elapsed() < Duration::from_secs(3600) {
                std::thread::sleep(Duration::from_millis(100));
            }
            0
        }
        Err(e) => {
            crate::log::write(&format!("eframe : {e}"));
            fatal_box(&format!("L'interface n'a pas pu démarrer.\n\n{e}"));
            1
        }
    }
}

fn fatal_box(msg: &str) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        MessageBoxW(None, &windows::core::HSTRING::from(msg), windows::core::w!("Explorateur de fichiers"), MB_ICONERROR);
    }
}

/// Dossier transmis par Windows entre guillemets. « "C:\\" » arrive sous la
/// forme `C:"` : la barre finale a protege le guillemet.
pub fn shell_arg(a: OsString) -> OsString {
    match a.to_string_lossy().strip_suffix('"') {
        Some(s) => format!("{s}\\").into(),
        None => a,
    }
}

/// Rend un argument independant du dossier courant.
pub fn absolute_arg(a: OsString) -> OsString {
    match Loc::from_key(&a.to_string_lossy()) {
        Loc::Dir(p) if !p.as_os_str().is_empty() => std::path::absolute(&p).unwrap_or(p).into(),
        _ => a,
    }
}

fn start_loc(a: &OsString) -> Loc {
    let s = a.to_string_lossy();
    let l = Loc::from_key(&s);
    match &l {
        Loc::Dir(p) => {
            // Un fichier sera reconnu a la lecture, hors du fil d'affichage.
            Loc::Dir(std::path::absolute(p).unwrap_or_else(|_| p.clone()))
        }
        _ => l,
    }
}

impl App {
    fn new(cc: &eframe::CreationContext, set: Settings, start: Vec<Loc>, restored: bool, updated: bool) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = cc.window_handle()
            && let RawWindowHandle::Win32(h) = h.as_raw()
        {
            chrome::install(h.hwnd.get(), &cc.egui_ctx);
        }
        let ctx = cc.egui_ctx.clone();
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        theme::install_fonts(&ctx);
        let (tx, rx) = channel();
        let exe = std::env::current_exe().unwrap_or_default();
        let active = set.active;
        let mut a = App {
            t: Theme::new(true, theme::system_accent()),
            saved: set.clone(),
            set,
            save_at: None,
            known: KnownDirs::load(),
            icons: Icons::new(&ctx),
            tabs: vec![],
            active: 0,
            next: 1,
            tx,
            rx,
            acts: vec![],
            menu: None,
            quick: vec![],
            drives: vec![],
            tree: HashMap::new(),
            drag: None,
            cut: HashSet::new(),
            cut_seq: 0,
            toasts: vec![],
            preview: None,
            undo: vec![],
            misc: Arc::new(Mutex::new(Resilient::new(exe.clone()))),
            net: Arc::new(Mutex::new(Resilient::new(exe.clone()))),
            recent: vec![],
            exe,
            faults: vec![],
            typed: Default::default(),
            release_pointer: false,
            closing: false,
            focus_search: false,
            options: false,
            is_default: false,
            update: Update::Idle,
            system_dark: true,
            sizes: Sizes::new(&ctx),
            search_due: None,
            panes: None,
            last_focus_check: Instant::now(),
            #[cfg(feature = "uitest")]
            script: crate::uitest::Script::load(),
            ctx,
        };
        a.retheme();
        for l in start {
            a.add_tab(l);
        }
        a.active = active.min(a.tabs.len().saturating_sub(1));
        // L'Accueil lit deja l'acces rapide.
        if a.tabs.iter().all(|t| t.loc != Loc::Home) {
            a.load_quick();
        }
        a.load_drives();
        if crate::shell::secure::is_elevated() {
            a.toast("Lancé en tant qu'administrateur : ce que vous ouvrez d'ici aura aussi tous les droits.");
        }
        if updated {
            a.toast(format!("Explorateur RS {} est installé.", update::current()));
        } else if restored {
            a.toast("L'explorateur a redémarré après un incident ; vos onglets ont été rouverts.");
        }
        a
    }

    fn retheme(&mut self) {
        let light = crate::shell::util::reg_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme");
        let dark = light == Some(0);
        #[cfg(feature = "uitest")]
        let dark = dark && std::env::var_os("EXPLORER_RS_LIGHT").is_none();
        self.system_dark = dark;
        self.t = Theme::skin(&self.set.skin, dark, theme::system_accent());
        let dark = self.t.dark;
        theme::apply_style(&self.ctx, &self.t);
        self.ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        chrome::set_dark(dark);
    }

    // ------------------------------------------------------------ fils

    /// Lance `f` sur un fil. Un echec de creation est signale, pas fatal.
    pub fn bg(&mut self, f: impl FnOnce(&dyn Fn(Ev)) + Send + 'static) -> bool {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let r = std::thread::Builder::new().spawn(move || {
            f(&|e| {
                let _ = tx.send(e);
                ctx.request_repaint();
            })
        });
        if r.is_err() {
            self.toast("Ressources système insuffisantes.");
        }
        r.is_ok()
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        let until = self.ctx.input(|i| i.time) + 6.0;
        let text = s.into();
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, until });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn load_quick(&mut self) {
        let misc = self.misc.clone();
        self.bg(move |tx| tx(Ev::Quick(shell_enum(&misc, CLSID_QUICK, 10))));
    }

    fn load_drives(&mut self) {
        self.bg(|tx| tx(Ev::Drives(drives())));
    }

    pub fn op(&mut self, what: What, op: Op) {
        let (exe, tab) = (self.exe.clone(), self.tab().id);
        self.bg(move |tx| tx(Ev::Op { tab, what, r: run_isolated(&exe, &op) }));
    }

    pub fn load_kids(&mut self, loc: &Loc) {
        let (key, loc, filter, net) = (loc.to_key(), loc.clone(), self.filter(), self.net.clone());
        self.bg(move |tx| {
            let kids = match &loc {
                Loc::ThisPc => {
                    let d = drives();
                    let k = d.iter().map(|d| Node { label: drive_label(d), loc: Loc::Dir(d.root.clone().into()) }).collect();
                    tx(Ev::Drives(d));
                    k
                }
                Loc::Network => shell_enum(&net, CLSID_NETWORK, 25)
                    .into_iter()
                    .filter(|i| i.path.starts_with("\\\\"))
                    .map(|i| Node { label: i.name, loc: Loc::Dir(i.path.into()) })
                    .collect(),
                Loc::Dir(p) => {
                    let e = fs::list_dir(p, &Cancel::default(), |_| {}).unwrap_or_default();
                    let v = compute_view(&e, Spec::default(), filter, &|_| String::new());
                    v.order
                        .iter()
                        .map(|i| &e[*i as usize])
                        .filter(|e| e.is_dir)
                        .take(2000)
                        .map(|e| Node { label: e.name.clone(), loc: Loc::Dir(e.path.clone()) })
                        .collect()
                }
                _ => vec![],
            };
            tx(Ev::Kids { key, kids });
        });
    }

    // ---------------------------------------------------------- onglets

    pub fn tab(&self) -> &Tab {
        // Invariant : il y a toujours au moins un onglet (cf. close_tab).
        &self.tabs[self.active.min(self.tabs.len() - 1)]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        let i = self.active.min(self.tabs.len() - 1);
        &mut self.tabs[i]
    }
    fn by_id(&mut self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn default_spec(&self, loc: &Loc) -> Spec {
        if let Some(s) = self.set.views.get(&loc.to_key().to_lowercase()) {
            return *s;
        }
        match loc {
            Loc::ThisPc | Loc::Network => Spec { mode: Mode::Tiles, ..Default::default() },
            Loc::Gallery => Spec { mode: Mode::Large, sort: Key::Modified, desc: true, group: Key::Modified },
            Loc::Home => Spec { mode: Mode::Tiles, ..Default::default() },
            Loc::Dir(p) if self.known.downloads.as_deref().is_some_and(|d| same_path(d, p)) => {
                Spec { sort: Key::Modified, desc: true, group: Key::Modified, ..Default::default() }
            }
            Loc::Dir(p) if self.known.pictures.as_deref().is_some_and(|d| is_inside(p, d)) => Spec { mode: Mode::Large, ..Default::default() },
            _ => Spec::default(),
        }
    }

    pub fn add_tab(&mut self, loc: Loc) {
        self.next += 1;
        let id = self.next;
        let spec = self.default_spec(&loc);
        let tab = Tab {
            id,
            hist: vec![Hist { loc: loc.clone(), scroll: Vec2::ZERO, sel: vec![] }],
            at: 0,
            loc,
            entries: Default::default(),
            view: Default::default(),
            state: Load::Loading(Instant::now()),
            job: 0,
            view_job: 0,
            cancel: Default::default(),
            watching: Default::default(),
            spec,
            sel: Default::default(),
            focus: None,
            anchor: None,
            scroll: Vec2::ZERO,
            scroll_to: Some(Vec2::ZERO),
            reveal: None,
            layout: Default::default(),
            collapsed: Default::default(),
            search: None,
            search_text: String::new(),
            address: None,
            address_new: false,
            rename: None,
            expect: vec![],
            expect_rename: false,
            band: None,
            busy: false,
            began: Instant::now(),
            cost: Duration::ZERO,
            stale: false,
            ready_at: Instant::now(),
            watched: None,
            watch: 0,
            open: Default::default(),
            area: Rect::ZERO,
        };
        let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(at, tab);
        self.active = at;
        self.open_tab(at);
    }

    fn close_tab(&mut self, id: u64) {
        let Some(i) = self.by_id(id) else { return };
        if self.tabs.len() == 1 {
            self.closing = true;
            self.ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        let t = self.tabs.remove(i);
        t.cancel.cancel();
        t.watching.cancel();
        self.trim_sizes();
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    fn remember_place(&mut self) {
        let t = self.tab_mut();
        let (scroll, sel) = (t.scroll, if t.sel.len() <= 1000 { t.sel_paths() } else { vec![] });
        let at = t.at;
        if let Some(h) = t.hist.get_mut(at) {
            h.scroll = scroll;
            h.sel = sel;
        }
    }

    pub fn go(&mut self, loc: Loc) {
        if self.tab().loc == loc && self.tab().search.is_none() {
            return self.refresh();
        }
        self.remember_place();
        let from = self.tab().loc.clone();
        let t = self.tab_mut();
        t.hist.truncate(t.at + 1);
        if t.hist.len() > 200 {
            t.hist.remove(0);
        }
        // En remontant, le dossier quitte reste selectionne.
        let sel = match (&loc, &from) {
            (Loc::Dir(a), Loc::Dir(b)) if b.parent() == Some(a) => vec![b.clone()],
            _ => vec![],
        };
        t.hist.push(Hist { loc, scroll: Vec2::ZERO, sel });
        t.at = t.hist.len() - 1;
        self.show_hist();
    }

    fn hist_to(&mut self, i: usize) {
        if i < self.tab().hist.len() && i != self.tab().at {
            self.remember_place();
            self.tab_mut().at = i;
            self.show_hist();
        }
    }

    fn show_hist(&mut self) {
        let t = self.tab();
        let Some(h) = t.hist.get(t.at).cloned() else { return };
        let spec = self.default_spec(&h.loc);
        let i = self.active;
        self.keep_recent();
        let t = self.tab_mut();
        t.loc = h.loc;
        t.spec = spec;
        discard(std::mem::take(&mut t.entries));
        t.view = Default::default();
        t.sel.clear();
        t.focus = None;
        t.anchor = None;
        t.rename = None;
        t.search = None;
        t.search_text.clear();
        t.address = None;
        t.collapsed.clear();
        t.band = None;
        t.scroll = h.scroll;
        t.scroll_to = Some(h.scroll);
        t.expect = h.sel;
        t.expect_rename = false;
        t.open.clear();
        self.search_due = None;
        self.open_tab(i);
        self.trim_sizes();
    }

    /// Garde le dossier affiche pour un retour immediat.
    fn keep_recent(&mut self) {
        const MAX: usize = 16;
        const MAX_ENTRIES: usize = 200_000;
        let filter = self.filter();
        let t = self.tab();
        if !matches!(t.state, Load::Ready) || t.search.is_some() || !t.open.is_empty() || t.entries.len() > MAX_ENTRIES / 2 {
            return;
        }
        let new = Recent { loc: t.loc.clone(), spec: t.spec, filter, entries: t.entries.clone(), view: t.view.clone() };
        self.recent.retain(|r| r.loc != new.loc);
        self.recent.push(new);
        while self.recent.len() > MAX || self.recent.iter().map(|r| r.entries.len()).sum::<usize>() > MAX_ENTRIES {
            discard(self.recent.remove(0).entries);
        }
    }

    /// Affiche un onglet qui vient de changer d'adresse : son contenu deja
    /// connu s'il y en a un, relu dans tous les cas.
    fn open_tab(&mut self, i: usize) {
        let filter = self.filter();
        let t = &self.tabs[i];
        let known = self.recent.iter().find(|r| r.loc == t.loc && r.spec == t.spec && r.filter == filter).map(|r| (r.entries.clone(), r.view.clone()));
        let Some((entries, view)) = known else { return self.load(i, false) };
        self.load(i, true);
        let (tab, job, expect) = (self.tabs[i].id, self.tabs[i].job, self.tabs[i].expect.clone());
        self.event(Ev::Listed { tab, job, entries, view, fin: true });
        // La vraie lecture est en route ; ce qu'on attend y est peut-etre.
        let t = &mut self.tabs[i];
        t.busy = true;
        if t.sel.is_empty() {
            t.expect = expect;
        }
    }

    /// Relit les onglets visibles dont le contenu a change. Un dossier long a
    /// lire et sans cesse modifie n'est pas relu en boucle.
    fn freshen(&mut self) {
        let shown = self.panes.map_or([self.tab().id; 2], |p| p.0);
        for i in 0..self.tabs.len() {
            let t = &self.tabs[i];
            if !t.stale || t.busy || !shown.contains(&t.id) {
                continue;
            }
            let wait = (t.cost * 4).min(Duration::from_secs(10)).saturating_sub(t.ready_at.elapsed());
            if wait.is_zero() { self.load(i, true) } else { self.ctx.request_repaint_after(wait) }
        }
    }

    pub fn refresh(&mut self) {
        let i = self.active;
        if let Some(d) = self.tab().loc.dir() {
            let d = d.to_string_lossy().into_owned();
            self.icons.forget(&d);
        }
        self.sizes.forget();
        // Actualisation demandee : on refait aussi la surveillance.
        self.tab_mut().watched = None;
        self.load(i, true);
        if self.tab().loc != Loc::Home {
            self.load_quick();
        }
        self.load_drives();
    }

    /// (Re)charge un onglet. `keep` : actualisation silencieuse.
    fn load(&mut self, i: usize, keep: bool) {
        self.next += 1;
        let job = self.next;
        let filter = self.filter();
        let (known, misc, net, types, quick) = (self.known.clone(), self.misc.clone(), self.net.clone(), self.icons.types.clone(), self.quick.clone());
        let Some(t) = self.tabs.get_mut(i) else { return };
        t.cancel.cancel();
        t.cancel = Cancel::default();
        t.job = job;
        t.stale = false;
        t.busy = true;
        t.began = Instant::now();
        if !keep {
            t.state = Load::Loading(Instant::now());
        }
        let (id, loc, spec, cancel, search) = (t.id, t.loc.clone(), t.spec, t.cancel.clone(), t.search.clone());
        let open = if self.set.tree && spec.mode == Mode::Details && search.is_none() { t.open.clone() } else { HashSet::new() };
        // La surveillance survit aux relectures : aucun changement ne passe entre deux.
        let want = loc.dir().filter(|_| search.is_none()).map(|d| (d.to_path_buf(), open.clone()));
        let mut watch: Vec<PathBuf> = vec![];
        if !keep || t.watched != want || t.watching.is() {
            t.watching.cancel();
            t.watching = Cancel::default();
            t.watch = job;
            if let Some((d, o)) = &want {
                watch.push(d.clone());
                watch.extend(o.iter().take(40).cloned());
            }
            t.watched = want;
        }
        let (watching, watch_id, sender, ctx) = (t.watching.clone(), t.watch, self.tx.clone(), self.ctx.clone());
        let sizes = if self.set.folder_sizes { self.sizes.table() } else { HashMap::new() };
        let started = self.bg(move |tx| {
            let body = || {
            // Avant la lecture : ce qui change pendant celle-ci sera signale.
            for d in watch {
                let (tx, ctx) = (sender.clone(), ctx.clone());
                fs::watch(d, watching.clone(), move || {
                    let _ = tx.send(Ev::Changed { tab: id, watch: watch_id });
                    ctx.request_repaint();
                });
            }
            let ty = |e: &Entry| type_name(&types, e);
            let send = |mut e: Vec<Entry>, fin: bool| {
                put_sizes(&mut e, &sizes);
                let view = if loc == Loc::Gallery && search.is_none() { group_by_month(&e) } else { compute_view(&e, spec, filter, &ty) };
                tx(Ev::Listed { tab: id, job, entries: Arc::new(e), view: Arc::new(view), fin });
            };
            let partial = |e: &[Entry]| send(e.to_vec(), false);
            if let Some(q) = &search {
                let pat = Pattern::new(q);
                let roots = match &loc {
                    Loc::Dir(p) => vec![p.clone()],
                    Loc::ThisPc => drives().into_iter().map(|d| d.root.into()).collect(),
                    _ => known.home.iter().cloned().collect(),
                };
                return send(fs::walk(roots, &cancel, filter, |e| pat.matches(&e.name), partial), true);
            }
            match &loc {
                Loc::ThisPc => {
                    let d = drives();
                    send(d.iter().map(drive_entry).collect(), true);
                    tx(Ev::Drives(d));
                }
                Loc::Network => send(shell_enum(&net, CLSID_NETWORK, 25).iter().map(|i| shell_entry(i, 0)).collect(), true),
                Loc::Home => {
                    let list = |q: &[ShellItem]| {
                        let mut v: Vec<Entry> = q.iter().filter(|i| i.folder).map(|i| shell_entry(i, 1)).collect();
                        v.extend(q.iter().filter(|i| !i.folder).map(|i| shell_entry(i, 2)));
                        v
                    };
                    if !quick.is_empty() && !keep {
                        send(list(&quick), false);
                    }
                    let mut q = shell_enum(&misc, CLSID_QUICK, 10);
                    if q.is_empty() {
                        q = quick;
                    }
                    let mut v = list(&q);
                    tx(Ev::Quick(q));
                    if !keep {
                        send(v.clone(), false);
                    }
                    // Dates et tailles ensuite : un fichier recent peut etre sur un partage lent.
                    // Ceux d'un serveur restent sans date : afficher l'Accueil ne contacte personne.
                    for e in v.iter_mut().filter(|e| e.section == 2 && !crate::shell::secure::is_remote(&e.path)) {
                        if let Ok(m) = std::fs::metadata(&e.path) {
                            let n = Entry::from_meta(e.path.clone(), e.name.clone(), &m);
                            *e = Entry { section: 2, ..n };
                        }
                    }
                    send(v, true);
                }
                Loc::Gallery => {
                    let ok = |e: &Entry| {
                        let x = e.ext().to_lowercase();
                        !e.is_dir && ["jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "tif", "tiff", "mp4", "mov", "mkv", "avi", "webm"].contains(&x.as_str())
                    };
                    send(fs::walk(known.pictures.iter().cloned().collect(), &cancel, Filter { hidden: false, ..filter }, ok, partial), true);
                }
                // Rechargement avec des dossiers deplies : pas d'etat intermediaire
                // sans leur contenu, la selection s'y perdrait.
                Loc::Dir(p) => match fs::list_dir(p, &cancel, |e| if open.is_empty() { partial(e) }) {
                    Ok(mut v) => {
                        fs::graft(&mut v, &open, &cancel);
                        send(v, true)
                    }
                    Err(e) => {
                        // Racine d'un serveur (\\srv) : seul le Shell sait la lister.
                        if p.to_string_lossy().starts_with("\\\\") {
                            let v = shell_enum(&net, &p.to_string_lossy(), 20);
                            if !v.is_empty() {
                                return send(v.iter().map(|i| shell_entry(i, 0)).collect(), true);
                            }
                        }
                        if p.is_file() {
                            let to = p.parent().map_or(Loc::ThisPc, |d| Loc::Dir(d.into()));
                            return tx(Ev::Gone { tab: id, job, to, pick: vec![p.clone()] });
                        }
                        if keep && e.kind() == std::io::ErrorKind::NotFound {
                            let up = p.ancestors().skip(1).find(|a| a.is_dir()).map(|a| Loc::Dir(a.into()));
                            return tx(Ev::Gone { tab: id, job, to: up.unwrap_or(Loc::ThisPc), pick: vec![] });
                        }
                        tx(Ev::Failed { tab: id, job, msg: describe(p, &e) });
                    }
                },
            }
            };
            // Sans reponse, l'onglet resterait sur « Chargement… » pour toujours.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).is_err() {
                tx(Ev::Failed { tab: id, job, msg: "Une erreur interne a interrompu la lecture. Appuyez sur F5 pour réessayer.".into() });
            }
        });
        if !started {
            self.event(Ev::Failed { tab: id, job, msg: "Ressources système insuffisantes. Appuyez sur F5 pour réessayer.".into() });
        }
    }

    pub fn filter(&self) -> Filter {
        Filter { hidden: self.set.show_hidden, system: false, dots: self.set.hide_dots }
    }

    /// Recalcule tri et groupes, sur un fil si le dossier est gros.
    fn reorder(&mut self, i: usize) {
        self.next += 1;
        let (job, filter, types) = (self.next, self.filter(), self.icons.types.clone());
        let Some(t) = self.tabs.get_mut(i) else { return };
        t.view_job = job;
        let (e, spec, id) = (t.entries.clone(), t.spec, t.id);
        let gallery = t.loc == Loc::Gallery && t.search.is_none();
        let make = move || {
            if gallery && spec.group == Key::Modified { group_by_month(&e) } else { compute_view(&e, spec, filter, &|x| type_name(&types, x)) }
        };
        if t.entries.len() < 3000 {
            t.view = Arc::new(make());
        } else {
            self.bg(move |tx| tx(Ev::Viewed { tab: id, job, view: Arc::new(make()) }));
        }
    }

    fn set_spec(&mut self, f: impl FnOnce(&mut Spec)) {
        let i = self.active;
        let before = self.tab().spec;
        f(&mut self.tab_mut().spec);
        let (now, key) = (self.tab().spec, self.tab().loc.to_key().to_lowercase());
        if now == before {
            return;
        }
        if self.tab().search.is_none() {
            if self.set.views.len() >= 500 {
                self.set.views.pop_first();
            }
            self.set.views.insert(key, now);
        }
        if (now.sort, now.desc, now.group) != (before.sort, before.desc, before.group) {
            self.want_sizes(i);
            self.apply_sizes(i);
            self.reorder(i);
        }
        if now.mode != before.mode && !self.tab().open.is_empty() {
            self.load(i, true);
        }
        self.tab_mut().reveal = self.tab().focus.filter(|f| self.tab().sel.contains(f));
    }

    // -------------------------------------------------------- evenements

    fn poll(&mut self) {
        self.icons.poll();
        // Borne : un flot d'evenements ne doit pas affamer l'affichage.
        for _ in 0..200 {
            let Ok(e) = self.rx.try_recv() else { return };
            self.event(e);
        }
        self.ctx.request_repaint();
    }

    fn event(&mut self, e: Ev) {
        match e {
            Ev::Listed { tab, job, entries, view, fin } => {
                let Some(i) = self.by_id(tab).filter(|i| self.tabs[*i].job == job) else { return };
                let t = &mut self.tabs[i];
                // On retrouve selection et focus par chemin.
                let old = std::mem::replace(&mut t.entries, entries);
                t.view = view;
                let mut want: HashSet<&Path> = t.sel.iter().filter_map(|s| old.get(*s as usize)).map(|e| e.path.as_path()).collect();
                let expect = std::mem::take(&mut t.expect);
                let found = |p: &PathBuf| t.entries.iter().any(|e| same_name(&e.path, p));
                let hit = !expect.is_empty() && (expect.len() > 50 || expect.iter().any(found));
                if hit {
                    want = expect.iter().map(PathBuf::as_path).collect();
                }
                let wanted: HashSet<String> = want.iter().map(|p| p.to_string_lossy().to_lowercase()).collect();
                let find = |p: &Path| t.entries.iter().position(|e| same_name(&e.path, p)).map(|i| i as u32);
                let focus = t.focus.and_then(|f| old.get(f as usize)).and_then(|e| find(&e.path));
                let renaming = t.rename.as_ref().and_then(|r| old.get(r.id as usize)).and_then(|e| find(&e.path));
                let sel: HashSet<u32> = if wanted.is_empty() {
                    HashSet::new()
                } else {
                    let m = |e: &Entry| wanted.contains(&e.path.to_string_lossy().to_lowercase());
                    t.view.order.iter().copied().filter(|i| t.entries.get(*i as usize).is_some_and(m)).collect()
                };
                t.sel = sel;
                t.focus = focus;
                t.anchor = focus;
                match (renaming, &mut t.rename) {
                    (Some(id), Some(r)) => r.id = id,
                    _ => t.rename = None,
                }
                t.band = None;
                if hit {
                    let first = t.view.order.iter().copied().find(|i| t.sel.contains(i));
                    t.focus = first;
                    t.anchor = first;
                    t.reveal = first;
                    if std::mem::take(&mut t.expect_rename)
                        && let Some(id) = first
                    {
                        t.rename = Some(Renaming { id, text: t.entries[id as usize].name.clone(), started: false, others: vec![] });
                    }
                } else if !fin || t.stale || t.expect_rename {
                    t.expect = expect;
                }
                if fin {
                    t.state = Load::Ready;
                    t.settled();
                    self.want_sizes(i);
                }
                discard(old);
            }
            Ev::Failed { tab, job, msg } => {
                if let Some(i) = self.by_id(tab).filter(|i| self.tabs[*i].job == job) {
                    let t = &mut self.tabs[i];
                    t.entries = Default::default();
                    t.view = Default::default();
                    t.sel.clear();
                    t.rename = None;
                    t.state = Load::Failed(msg);
                    t.watched = None;
                    t.settled();
                }
            }
            Ev::Gone { tab, job, to, pick } => {
                if let Some(i) = self.by_id(tab).filter(|i| self.tabs[*i].job == job) {
                    let was = std::mem::replace(&mut self.active, i);
                    self.recent.retain(|r| r.loc != self.tabs[i].loc);
                    let t = &mut self.tabs[i];
                    t.settled();
                    // Revenir en arriere ne doit pas y retomber.
                    if let Some(h) = t.hist.get_mut(t.at) {
                        *h = Hist { loc: to, scroll: Vec2::ZERO, sel: pick };
                    }
                    t.state = Load::Loading(Instant::now());
                    self.show_hist();
                    self.active = was;
                }
            }
            Ev::Viewed { tab, job, view } => {
                if let Some(i) = self.by_id(tab).filter(|i| self.tabs[*i].view_job == job) {
                    // Le dossier a pu etre relu entre-temps : indices a verifier.
                    if view.order.iter().all(|x| (*x as usize) < self.tabs[i].entries.len()) {
                        self.tabs[i].view = view;
                    }
                }
            }
            Ev::Changed { tab, watch } => {
                self.sizes.touch();
                if let Some(i) = self.by_id(tab).filter(|i| self.tabs[*i].watch == watch) {
                    self.tabs[i].stale = true;
                }
            }
            Ev::Kids { key, kids } => {
                self.tree.entry(key).or_default().kids = Some(kids);
            }
            Ev::Quick(v) => {
                if !v.is_empty() {
                    self.quick = v;
                }
            }
            Ev::Drives(d) => self.drives = d,
            Ev::Clip { files, cut, dest } => {
                let src: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
                if let Some(bad) = src.iter().find(|s| is_inside(&dest, s) && s.is_absolute()) {
                    if !(cut && same_path(&dest, bad.parent().unwrap_or(bad))) {
                        return self.toast("Le dossier de destination est un sous-dossier du dossier source.");
                    }
                }
                let dest = dest.to_string_lossy().into_owned();
                if cut {
                    clipboard::clear();
                    self.cut.clear();
                    self.op(What::Move, Op::Move { src: files, dest });
                } else {
                    self.op(What::Copy, Op::Copy { src: files, dest });
                }
            }
            Ev::Preview { path, text } => {
                if self.preview.as_ref().is_some_and(|p| p.0 == path) {
                    self.preview = Some((path, text));
                }
            }
            Ev::Toast(s) => self.toast(s),
            Ev::Update(u) => {
                // Le panneau peut etre ferme, ou trop etroit pour le message.
                if let Update::Failed(e) = &u {
                    self.toast(e.clone());
                }
                self.update = u;
            }
            Ev::Updated => self.restart(),
            Ev::NavigateTo(l) => self.go(l),
            Ev::Crumbs { pos, items } => {
                let icon = self.icons.folder(self.px(16.0));
                let it = items
                    .into_iter()
                    .map(|l| {
                        let mut m = item(self.title(&l), Some(Ic::G(gl::FOLDER)), Act::Go(l));
                        m.tex = icon.as_ref().map(|t| t.id());
                        m
                    })
                    .collect::<Vec<_>>();
                if !it.is_empty() {
                    self.menu = Some(Menu::new(pos, it));
                }
            }
            Ev::Op { tab, what, r } => self.op_done(tab, what, r),
        }
    }

    fn op_done(&mut self, tab: u64, what: What, r: OpResult) {
        if let Some(e) = &r.error {
            self.toast(e.trim().to_string());
        }
        if let Some(d) = r.navigate {
            return self.go(Loc::Dir(d.into()));
        }
        let made: Vec<String> = r.done.iter().filter_map(|d| d.1.clone()).collect();
        let back = || r.done.iter().rev().filter_map(|(a, b)| b.clone().map(|b| (b, a.clone()))).collect::<Vec<_>>();
        let undo = match what {
            What::Copy | What::New if !made.is_empty() => Some(Undo::Trash(made.clone())),
            What::Move | What::Rename if !made.is_empty() => Some(Undo::Pairs(back())),
            What::Delete if !made.is_empty() => Some(Undo::Restore(made.clone())),
            _ => None,
        };
        if let Some(u) = undo {
            self.undo.push(u);
            if self.undo.len() > 50 {
                self.undo.remove(0);
            }
        }
        if what == What::Pin {
            self.load_quick();
        }
        if matches!(what, What::Copy | What::Move | What::Rename | What::New)
            && let Some(i) = self.by_id(tab)
        {
            self.expect(i, made.into_iter().map(PathBuf::from).collect(), what == What::New);
        }
        match r.verb.as_deref() {
            Some("rename") => self.acts.push(Act::Rename),
            Some("cut") => self.acts.push(Act::Cut),
            Some("copy") => self.acts.push(Act::Copy),
            Some("paste") => self.acts.push(Act::Paste(None)),
            Some("delete") => self.acts.push(Act::Delete),
            Some("open") => self.acts.push(Act::Open),
            _ => {}
        }
        // La surveillance couvre les dossiers locaux ; ceci couvre le reste.
        if !matches!(what, What::Open | What::Quiet) {
            for i in 0..self.tabs.len() {
                let t = &mut self.tabs[i];
                if t.loc.dir().is_some() && matches!(t.state, Load::Ready) {
                    t.stale = true;
                    t.cost = Duration::ZERO;
                }
            }
        }
    }

    /// Selectionnera ces chemins au prochain chargement de l'onglet.
    fn expect(&mut self, i: usize, paths: Vec<PathBuf>, rename: bool) {
        let t = &mut self.tabs[i];
        let here = t.dir();
        if !paths.is_empty() && paths.iter().any(|p| p.parent().map(Path::to_path_buf) == here) {
            t.expect = paths;
            t.expect_rename = rename;
        }
    }

    // ----------------------------------------------------------- actions

    pub fn act(&mut self, a: Act) {
        match a {
            Act::Nop => {}
            Act::Go(l) => self.go(l),
            Act::Tab(l) => self.add_tab(l),
            Act::CloseTab(i) => self.close_tab(i),
            Act::CloseOthers(id) => {
                let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).filter(|x| *x != id).collect();
                ids.into_iter().for_each(|i| self.close_tab(i));
            }
            Act::Select(id) => {
                if let Some(i) = self.by_id(id) {
                    self.active = i;
                }
            }
            Act::Back => {
                if self.tab().search.is_some() {
                    self.end_search();
                } else if self.tab().at > 0 {
                    self.hist_to(self.tab().at - 1)
                }
            }
            Act::Forward => self.hist_to(self.tab().at + 1),
            Act::Hist(i) => self.hist_to(i),
            Act::Up => {
                if let Some(p) = self.tab().loc.parent() {
                    self.go(p)
                }
            }
            Act::Refresh => self.refresh(),
            Act::Open => self.open_selection(),
            Act::OpenTabs => {
                let v: Vec<Loc> = self.tab().selected().iter().filter(|e| e.is_dir).take(20).map(|e| Loc::Dir(e.path.clone())).collect();
                v.into_iter().for_each(|l| self.add_tab(l));
            }
            Act::OpenWith => {
                if let Some(p) = self.one_path() {
                    self.op(What::Open, Op::OpenWith { path: p });
                }
            }
            Act::Window(l) => {
                let mut c = std::process::Command::new(&self.exe);
                c.args(l.map(|l| l.to_key()));
                if let Err(e) = c.spawn() {
                    self.toast(e.to_string());
                }
            }
            Act::Cut => self.to_clipboard(true),
            Act::Copy => self.to_clipboard(false),
            Act::Paste(into) => {
                if let Some(dest) = into.or_else(|| self.tab().dir()) {
                    self.bg(move |tx| {
                        if let Some((files, cut)) = clipboard::get_files() {
                            tx(Ev::Clip { files, cut, dest });
                        }
                    });
                }
            }
            Act::CopyPath => {
                let mut v = self.tab().sel_paths();
                if v.is_empty() {
                    v.extend(self.tab().dir());
                }
                let s: Vec<String> = v.iter().map(|p| format!("\"{}\"", p.display())).collect();
                if !s.is_empty() {
                    self.ctx.copy_text(s.join("\r\n"));
                }
            }
            Act::Rename => self.start_rename(),
            Act::Delete | Act::DeleteForever => {
                if self.can_modify() {
                    let src = strings(&self.tab().sel_paths());
                    self.op(What::Delete, Op::Delete { src, permanent: matches!(a, Act::DeleteForever) });
                }
            }
            Act::Undo => match self.undo.pop() {
                Some(Undo::Pairs(pairs)) => self.op(What::Undo, Op::Pairs { pairs }),
                Some(Undo::Trash(src)) => self.op(What::Undo, Op::Delete { src, permanent: false }),
                Some(Undo::Restore(binned)) => self.op(What::Undo, Op::Restore { binned }),
                None => {}
            },
            Act::NewFolder => self.create(true),
            Act::NewText => self.create(false),
            Act::Zip => self.zip(),
            Act::Unzip => self.unzip(),
            Act::Props => {
                let mut paths = strings(&self.tab().sel_paths());
                if paths.is_empty() {
                    paths.push(self.tab().loc.icon_path());
                }
                self.op(What::Quiet, Op::Verb { paths, verb: "properties".into() });
            }
            Act::Share => {
                let paths = strings(&self.tab().sel_paths());
                self.op(What::Quiet, Op::Verb { paths, verb: "Windows.ModernShare".into() });
            }
            Act::Verb(p, verb) => self.op(What::Pin, Op::Verb { paths: vec![p.to_string_lossy().into()], verb: verb.into() }),
            Act::Terminal => {
                let sel = self.tab().selected();
                let dir = match sel[..] {
                    [e] if e.is_dir => Some(e.path.clone()),
                    _ => self.tab().dir(),
                };
                if let Some(d) = dir {
                    self.program("wt", d);
                }
            }
            Act::Classic(p) => {
                let paths = strings(&self.tab().sel_paths());
                let dir = self.tab().loc.icon_path();
                let ppp = self.ctx.pixels_per_point();
                let o = self.ctx.input(|i| i.viewport().inner_rect).map_or(pos2(0.0, 0.0), |r| r.min);
                let (x, y) = (((o.x + p.x) * ppp) as i32, ((o.y + p.y) * ppp) as i32);
                let extended = self.ctx.input(|i| i.modifiers.shift);
                self.op(What::Menu, Op::Menu { dir, paths, x, y, extended });
            }
            Act::Sort(k) => self.set_spec(|s| {
                if s.sort != k {
                    s.sort = k;
                    // Dates et tailles : les plus grandes d'abord.
                    s.desc = matches!(k, Key::Modified | Key::Created | Key::Size);
                }
            }),
            Act::Desc(d) => self.set_spec(|s| s.desc = d),
            Act::Group(k) => self.set_spec(|s| s.group = k),
            Act::View(m) => self.set_spec(|s| s.mode = m),
            Act::TogglePane(p) => self.set.pane = if self.set.pane == p { Pane::None } else { p },
            Act::Hidden => {
                self.set.show_hidden ^= true;
                self.tree.clear();
                (0..self.tabs.len()).for_each(|i| self.load(i, true));
            }
            Act::Ext => self.set.show_ext ^= true,
            Act::Compact => self.set.compact ^= true,
            Act::Checkboxes => self.set.checkboxes ^= true,
            Act::NavPane => self.set.nav_pane ^= true,
            Act::Settings => {
                self.options ^= true;
                // Relu a chaque ouverture : un autre logiciel a pu le changer.
                self.is_default = assoc::is_default(HKEY_CURRENT_USER, assoc::CLASSES, &self.exe);
            }
            Act::Default => self.toggle_default(),
            Act::Update => self.run_update(),
            Act::Skin(s) => {
                self.set.skin = s.into();
                self.retheme();
            }
            Act::Set(o) => self.toggle(o),
            Act::Expand(p) => {
                let i = self.active;
                let t = self.tab_mut();
                if !t.open.remove(&p) {
                    t.open.insert(p);
                }
                self.load(i, true);
            }
            Act::OtherPane => {
                if let Some((p, side)) = self.panes {
                    self.act(Act::Select(p[1 - side]));
                }
            }
            Act::ToOther(copy) => {
                if let Some(dest) = self.other_dir() {
                    let paths = self.tab().sel_paths();
                    self.drop_files(paths, dest, copy);
                }
            }
            Act::All => {
                let t = self.tab_mut();
                t.sel = t.view.order.iter().copied().collect();
            }
            Act::NoSel => self.tab_mut().sel.clear(),
            Act::Invert => {
                let t = self.tab_mut();
                t.sel = t.view.order.iter().copied().filter(|i| !t.sel.contains(i)).collect();
            }
            Act::EditAddress => {
                let s = match &self.tab().loc {
                    Loc::Dir(p) => p.to_string_lossy().into_owned(),
                    l => self.title(l),
                };
                let t = self.tab_mut();
                t.address = Some(s);
                t.address_new = true;
            }
            Act::FocusSearch => self.focus_search = true,
            Act::Drop { paths, dest, copy } => self.drop_files(paths, dest, copy),
            #[cfg(feature = "uitest")]
            Act::Panic => panic!("panique de test"),
        }
    }

    fn toggle_default(&mut self) {
        // Un exe pose dans un dossier modifiable par tous pourrait etre
        // remplace, et Windows l'ouvrirait ensuite sans cesse.
        let pf = crate::shell::util::known_dir(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles);
        let r = if self.is_default {
            assoc::disable(HKEY_CURRENT_USER, assoc::CLASSES)
        } else if !pf.is_some_and(|d| is_inside(&self.exe, &d)) {
            Err("Réservé à la version installée : lancez d'abord le setup.".into())
        } else if crate::shell::secure::is_elevated() {
            Err("Relancez l'explorateur sans droits administrateur pour changer ce réglage.".into())
        } else {
            assoc::enable(HKEY_CURRENT_USER, assoc::CLASSES, &self.exe)
        };
        self.is_default = assoc::is_default(HKEY_CURRENT_USER, assoc::CLASSES, &self.exe);
        match r {
            Err(e) => self.toast(e),
            Ok(()) if self.is_default => self.toast("Les dossiers, les lecteurs et Win+E s'ouvriront ici."),
            Ok(()) => self.toast("L'Explorateur de Windows est de nouveau celui par défaut."),
        }
    }

    fn run_update(&mut self) {
        let failed = |e: String| Ev::Update(Update::Failed(e));
        let (now, started) = match self.update.clone() {
            Update::Checking | Update::Loading(_) | Update::Installing => return,
            Update::Ready(r) => {
                let (exe, owner) = (self.exe.clone(), chrome::HWND_MAIN.load(Relaxed));
                let go = self.bg(move |tx| {
                    let s = match update::fetch(&r, &|n| tx(Ev::Update(Update::Loading(n)))) {
                        Ok(s) => s,
                        Err(e) => return tx(failed(e)),
                    };
                    tx(Ev::Update(Update::Installing));
                    let op = Op::Setup { path: s.path().to_string_lossy().into(), owner };
                    #[cfg(not(feature = "uitest"))]
                    let o = run_isolated(&exe, &op);
                    // Les tests n'installent rien : ils imposent le verdict.
                    #[cfg(feature = "uitest")]
                    let o = {
                        let v = std::env::var("EXPLORER_RS_SETUP").unwrap_or_default();
                        crate::log::write(&format!("setup controle, non lance : {exe:?} {op:?}"));
                        std::thread::sleep(Duration::from_millis(900));
                        OpResult { ok: v == "ok", aborted: v == "non", error: Some("Échec simulé".into()), ..Default::default() }
                    };
                    drop(s);
                    tx(match o {
                        o if o.ok => Ev::Updated,
                        // Refuse a la demande de Windows : on peut recommencer.
                        o if o.aborted => Ev::Update(Update::Ready(r)),
                        o => failed(o.error.unwrap_or_default()),
                    });
                });
                (Update::Loading(0), go)
            }
            _ => {
                let go = self.bg(move |tx| {
                    tx(match update::check() {
                        Ok(Some(r)) => Ev::Update(Update::Ready(r)),
                        Ok(None) => Ev::Update(Update::Latest),
                        Err(e) => failed(e),
                    })
                });
                (Update::Checking, go)
            }
        };
        if started {
            self.update = now;
        }
    }

    /// Ouvre la version qui vient d'etre installee, avec les memes onglets.
    fn restart(&mut self) {
        let pf = crate::shell::util::known_dir(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles);
        let exe = pf.map(|d| d.join(r"Explorateur RS\explorer-rs.exe")).filter(|p| p.is_file()).unwrap_or_else(|| self.exe.clone());
        #[cfg(feature = "uitest")]
        let exe = { let _ = exe; self.exe.clone() };
        self.closing = true;
        self.persist();
        match std::process::Command::new(exe).arg("--updated").spawn() {
            Ok(_) => self.ctx.send_viewport_cmd(ViewportCommand::Close),
            Err(_) => {
                self.closing = false;
                self.update = Update::Latest;
                self.toast("Mise à jour installée : fermez puis rouvrez l'explorateur.");
            }
        }
    }

    fn toggle(&mut self, o: Opt) {
        let v = match o {
            Opt::Dots => &mut self.set.hide_dots,
            Opt::Tree => &mut self.set.tree,
            Opt::Instant => &mut self.set.instant,
            Opt::Sizes => &mut self.set.folder_sizes,
            Opt::Dual => &mut self.set.dual,
        };
        *v ^= true;
        match o {
            Opt::Dots => {
                self.tree.clear();
                (0..self.tabs.len()).for_each(|i| self.load(i, true));
            }
            Opt::Tree => {
                self.tabs.iter_mut().for_each(|t| t.open.clear());
                (0..self.tabs.len()).for_each(|i| self.load(i, true));
            }
            Opt::Sizes => {
                self.trim_sizes();
                (0..self.tabs.len()).for_each(|i| self.load(i, true));
            }
            Opt::Instant | Opt::Dual => {}
        }
    }

    // --------------------------------------------------- double volet

    /// Remet d'accord volets et onglets ; faux si un seul volet est affiche.
    pub fn sync_panes(&mut self) -> bool {
        if !self.set.dual {
            self.panes = None;
            return false;
        }
        let cur = self.tab().id;
        let beside = |s: &Self| s.tabs.get(s.active + 1).or_else(|| s.active.checked_sub(1).and_then(|i| s.tabs.get(i))).map(|t| t.id);
        let (mut p, mut side) = match self.panes {
            Some(x) => x,
            None => {
                let other = beside(self).unwrap_or_else(|| {
                    self.add_tab(self.tab().loc.clone());
                    let id = self.tab().id;
                    self.active = self.by_id(cur).unwrap_or(0);
                    id
                });
                ([cur, other], 0)
            }
        };
        if p[side] != cur {
            if p[1 - side] == cur { side = 1 - side } else { p[side] = cur }
        }
        if self.by_id(p[1 - side]).is_none() {
            match beside(self) {
                Some(id) => p[1 - side] = id,
                None => {
                    // L'autre onglet a ete ferme et il n'en reste qu'un.
                    self.set.dual = false;
                    self.panes = None;
                    return false;
                }
            }
        }
        self.panes = Some((p, side));
        true
    }

    pub fn other_dir(&self) -> Option<PathBuf> {
        let (p, side) = self.panes?;
        self.tabs.iter().find(|t| t.id == p[1 - side])?.dir()
    }

    // --------------------------------------------- tailles de dossiers

    fn trim_sizes(&mut self) {
        let on = self.set.folder_sizes;
        let shown: HashSet<&Path> = self.tabs.iter().flat_map(|t| t.loc.dir().into_iter().chain(t.open.iter().map(PathBuf::as_path))).collect();
        self.sizes.keep_only(|p| on && p.parent().is_some_and(|d| shown.contains(d)));
    }

    /// Trier par taille demande celle de tous les dossiers, pas des seuls visibles.
    fn want_sizes(&mut self, i: usize) {
        let t = &self.tabs[i];
        if self.set.folder_sizes && t.spec.sort == Key::Size {
            let e = t.entries.clone();
            e.iter().filter(|e| e.is_dir && e.drive.is_none() && e.attrs & A_REPARSE == 0).take(3000).for_each(|e| {
                self.sizes.get(&e.path);
            });
        }
    }

    fn apply_sizes(&mut self, i: usize) {
        if self.set.folder_sizes {
            let s = self.sizes.table();
            let e: &mut Vec<Entry> = Arc::make_mut(&mut self.tabs[i].entries);
            put_sizes(e, &s);
        }
    }

    fn one_path(&self) -> Option<String> {
        self.tab().selected().first().map(|e| e.path.to_string_lossy().into_owned())
    }

    /// Les elements selectionnes peuvent-ils etre renommes ou supprimes ?
    pub fn can_modify(&self) -> bool {
        let t = self.tab();
        // Appele a chaque image : ni tri ni copie de la selection.
        let mut s = t.chosen().peekable();
        s.peek().is_some() && s.all(|e| e.drive.is_none() && e.section != 1) && !matches!(t.loc, Loc::Network | Loc::ThisPc)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn open_selection(&mut self) {
        let sel: Vec<Entry> = self.tab().selected().into_iter().cloned().collect();
        let (dirs, files): (Vec<_>, Vec<_>) = sel.into_iter().partition(|e| e.is_dir);
        if files.len() > 15 {
            return self.toast("Trop de fichiers sélectionnés pour être ouverts en même temps.");
        }
        for f in files {
            self.op(What::Open, Op::Open { path: f.path.to_string_lossy().into() });
        }
        for (i, d) in dirs.into_iter().take(20).enumerate() {
            if i == 0 { self.go(Loc::Dir(d.path)) } else { self.add_tab(Loc::Dir(d.path)) }
        }
    }

    fn to_clipboard(&mut self, cut: bool) {
        if cut && !self.can_modify() {
            return;
        }
        let paths = self.tab().sel_paths();
        if paths.is_empty() {
            return;
        }
        if clipboard::set_files(chrome::HWND_MAIN.load(Relaxed), &paths, cut) {
            self.cut = if cut { paths.into_iter().collect() } else { HashSet::new() };
            self.cut_seq = clipboard::sequence();
        } else {
            self.toast("Le Presse-papiers est utilisé par une autre application.");
        }
    }

    fn start_rename(&mut self) {
        if !self.can_modify() {
            return;
        }
        let t = self.tab_mut();
        let id = t.focus.filter(|f| t.sel.contains(f)).or_else(|| t.sel.iter().min().copied());
        if let Some(id) = id
            && let Some(e) = t.entry(id)
        {
            let text = e.name.clone();
            // Les noms ne se suivent qu'a l'interieur d'un meme dossier.
            let up = e.parent;
            let mut others: Vec<u32> =
                t.view.order.iter().copied().filter(|i| *i != id && t.sel.contains(i) && t.entry(*i).is_some_and(|e| e.parent == up)).collect();
            others.truncate(5000);
            t.reveal = Some(id);
            t.rename = Some(Renaming { id, text, started: false, others });
        }
    }

    /// Valide le renommage en cours ; un nom interdit garde le champ ouvert.
    pub fn commit_rename(&mut self) {
        let Some(r) = self.tab_mut().rename.take() else { return };
        let Some(e) = self.tab().entry(r.id).cloned() else { return };
        let name = r.text.trim().trim_end_matches('.').to_string();
        if name == e.name && r.others.is_empty() || name.is_empty() {
            return;
        }
        if let Err(m) = fs::check_name(&name) {
            self.toast(m);
            self.tab_mut().rename = Some(Renaming { started: false, ..r });
            return;
        }
        let target = |e: &Entry, n: &str| e.path.with_file_name(n).to_string_lossy().into_owned();
        let mut pairs = Vec::new();
        let stem = |n: &str, e: &Entry| if e.ext().is_empty() { n.to_string() } else { n.rsplit_once('.').map_or(n, |s| s.0).to_string() };
        let base = stem(&name, &e);
        // A plusieurs, tous sont numerotes, le premier compris.
        let first = match e.ext() {
            _ if r.others.is_empty() => name.clone(),
            "" => format!("{base} (1)"),
            x => format!("{base} (1).{x}"),
        };
        if first != e.name {
            pairs.push((e.path.to_string_lossy().into_owned(), target(&e, &first)));
        }
        for (k, o) in r.others.iter().filter_map(|i| self.tab().entry(*i)).enumerate() {
            let ext = if o.ext().is_empty() { String::new() } else { format!(".{}", o.ext()) };
            pairs.push((o.path.to_string_lossy().into_owned(), target(o, &format!("{base} ({}){ext}", k + 2))));
        }
        self.op(What::Rename, Op::Pairs { pairs });
    }

    fn create(&mut self, folder: bool) {
        let Some(dir) = self.tab().dir() else { return };
        let (exe, tab) = (self.exe.clone(), self.tab().id);
        self.bg(move |tx| {
            let p = if folder { unique_name(&dir, "Nouveau dossier", "") } else { unique_name(&dir, "Nouveau document texte", ".txt") };
            let r = if folder { std::fs::create_dir(&p) } else { std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map(|_| ()) };
            let done = vec![(String::new(), Some(p.to_string_lossy().into_owned()))];
            let r = match r {
                Ok(()) => OpResult { ok: true, done, ..Default::default() },
                // Dossier protege : IFileOperation demandera l'elevation.
                Err(e) if folder && e.kind() == std::io::ErrorKind::PermissionDenied => {
                    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    run_isolated(&exe, &Op::NewFolder { dir: dir.to_string_lossy().into(), name })
                }
                Err(e) => OpResult { error: Some(e.to_string()), ..Default::default() },
            };
            tx(Ev::Op { tab, what: What::New, r });
        });
    }

    fn program(&mut self, name: &str, dir: PathBuf) {
        self.op(What::Quiet, Op::Run { file: name.into(), dir: dir.to_string_lossy().into_owned() });
    }

    fn pack(&mut self, note: &str, out: PathBuf, job: impl FnOnce(&Path) -> Result<(), String> + Send + 'static) {
        self.toast(note);
        let tab = self.tab().id;
        PACKING.fetch_add(1, Relaxed);
        let started = self.bg(move |tx| {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&out))).unwrap_or_else(|_| Err("Une erreur interne a interrompu l'opération.".into()));
            PACKING.fetch_sub(1, Relaxed);
            let r = match r {
                Ok(()) => OpResult { ok: true, done: vec![(String::new(), Some(out.to_string_lossy().into()))], ..Default::default() },
                Err(e) => OpResult { error: Some(e), ..Default::default() },
            };
            tx(Ev::Op { tab, what: What::New, r });
        });
        if !started {
            PACKING.fetch_sub(1, Relaxed);
        }
    }

    fn zip(&mut self) {
        let (Some(dir), sel) = (self.tab().dir(), self.tab().selected()) else { return };
        let Some(first) = sel.first() else { return };
        let stem = if first.is_dir { first.name.clone() } else { first.path.file_stem().unwrap_or_default().to_string_lossy().into() };
        let out = unique_name(&dir, &stem, ".zip");
        let tmp = unique_name(&dir, &format!("~{stem}-{}", std::process::id()), ".zip");
        let names: Vec<OsString> = self.tab().sel_paths().iter().filter_map(|p| p.strip_prefix(&dir).ok()).map(Into::into).collect();
        self.pack("Compression en cours…", out, move |out| crate::archive::create(&dir, &names, &tmp, out));
    }

    fn unzip(&mut self) {
        let Some(e) = self.tab().selected().first().map(|e| (*e).clone()) else { return };
        let Some(dir) = e.path.parent().map(Path::to_path_buf) else { return };
        let stem = e.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let out = unique_name(&dir, &stem, "");
        let tmp = unique_name(&dir, &format!("~{stem}-{}", std::process::id()), "");
        self.pack("Extraction en cours…", out, move |out| crate::archive::extract(&e.path, &tmp, out));
    }

    fn drop_files(&mut self, paths: Vec<PathBuf>, dest: PathBuf, copy: bool) {
        // Deposer un element la ou il est deja, ou sur lui-meme : rien a faire.
        let src: Vec<PathBuf> =
            paths.into_iter().filter(|p| !same_path(p, &dest) && (copy || !p.parent().is_some_and(|q| same_path(q, &dest)))).collect();
        if src.is_empty() {
            return;
        }
        if src.iter().any(|p| is_inside(&dest, p)) {
            return self.toast("Le dossier de destination est un sous-dossier du dossier source.");
        }
        let (src, dest) = (strings(&src), dest.to_string_lossy().into_owned());
        if copy { self.op(What::Copy, Op::Copy { src, dest }) } else { self.op(What::Move, Op::Move { src, dest }) }
    }

    pub fn start_search(&mut self, q: String) {
        if q.trim().is_empty() {
            return self.end_search();
        }
        let i = self.active;
        self.search_due = None;
        if self.tab().search.is_none() {
            self.keep_recent();
        }
        let t = self.tab_mut();
        // Saisie en cours : les resultats precedents restent jusqu'aux suivants.
        let again = t.search.replace(q).is_some();
        t.sel.clear();
        t.focus = None;
        t.anchor = None;
        t.rename = None;
        if !again {
            t.entries = Default::default();
            t.view = Default::default();
        }
        t.scroll_to = Some(Vec2::ZERO);
        t.spec.group = Key::None;
        if t.spec.mode != Mode::Details {
            t.spec.mode = Mode::Details;
        }
        self.load(i, false);
    }

    /// Recherche pendant la saisie, une fois les touches posees.
    fn live_search(&mut self) {
        if self.search_due.is_none_or(|d| d > Instant::now()) {
            return;
        }
        self.search_due = None;
        let q = self.tab().search_text.clone();
        if q.trim().is_empty() {
            self.end_search();
        } else if self.tab().search.as_ref() != Some(&q) {
            self.start_search(q);
        }
    }

    pub fn end_search(&mut self) {
        self.search_due = None;
        if self.tab().search.is_some() {
            self.show_hist();
        }
        self.tab_mut().search_text.clear();
    }

    pub fn commit_address(&mut self, s: String) {
        self.tab_mut().address = None;
        match loc::parse_typed(&s, &self.tab().loc, &self.known) {
            Some(Typed::Loc(Loc::Dir(p))) => {
                // Un fichier saisi s'ouvre, un dossier s'affiche.
                self.bg(move |tx| {
                    if p.is_file() {
                        let exe = std::env::current_exe().unwrap_or_default();
                        let r = run_isolated(&exe, &Op::Open { path: p.to_string_lossy().into() });
                        tx(Ev::Op { tab: 0, what: What::Open, r });
                    } else {
                        tx(Ev::NavigateTo(Loc::Dir(p)));
                    }
                });
            }
            Some(Typed::Loc(l)) => self.go(l),
            Some(Typed::Program(p)) => {
                let d = self.tab().dir().or_else(|| self.known.home.clone()).unwrap_or_default();
                self.program(&p, d);
            }
            Some(Typed::Url(u)) => self.op(What::Quiet, Op::Run { file: u, dir: String::new() }),
            None => {}
        }
    }

    /// Sous-dossiers proposes par un chevron de la barre d'adresses.
    pub fn crumb_menu(&mut self, loc: Loc, pos: Pos2) {
        if loc == Loc::ThisPc {
            let items = self.drives.iter().map(|d| Loc::Dir(d.root.clone().into())).collect();
            return self.event(Ev::Crumbs { pos, items });
        }
        let filter = self.filter();
        if let Loc::Dir(p) = loc {
            self.bg(move |tx| {
                let e = fs::list_dir(&p, &Cancel::default(), |_| {}).unwrap_or_default();
                let v = compute_view(&e, Spec::default(), filter, &|_| String::new());
                let items = v.order.iter().map(|i| &e[*i as usize]).filter(|e| e.is_dir).take(500).map(|e| Loc::Dir(e.path.clone())).collect();
                tx(Ev::Crumbs { pos, items });
            });
        }
    }

    // --------------------------------------------------------- libelles

    pub fn px(&self, pt: f32) -> u32 {
        (pt * self.ctx.pixels_per_point()).round().max(8.0) as u32
    }

    pub fn title(&self, l: &Loc) -> String {
        if let Loc::Dir(p) = l {
            if let Some(n) = self.icons.names.get(&*p.to_string_lossy())
                && p.parent().is_some()
                && !self.known.list.iter().any(|k| same_path(&k.1, p))
            {
                return n.clone();
            }
        }
        l.title(&self.known, |r| self.drive_name(r))
    }

    pub fn drive_name(&self, root: &str) -> Option<String> {
        self.drives.iter().find(|d| d.root.eq_ignore_ascii_case(root)).map(drive_label)
    }

    /// Nom affiche : localise pour un dossier, sans extension si demande.
    pub fn label<'a>(&'a self, e: &'a Entry) -> std::borrow::Cow<'a, str> {
        use crate::shell::secure::*;
        if e.is_dir {
            if e.attrs & (A_READONLY | A_SYSTEM) != 0
                && let Some(n) = self.icons.names.get(&*e.path.to_string_lossy())
            {
                return visible_name(n);
            }
            return visible_name(&e.name);
        }
        let x = e.ext();
        let hide = (!self.set.show_ext || x.eq_ignore_ascii_case("lnk") || x.eq_ignore_ascii_case("url")) && !is_disguised(&e.name);
        visible_name(if hide && !x.is_empty() && e.name.len() > x.len() + 1 { &e.name[..e.name.len() - x.len() - 1] } else { &e.name })
    }

    // ----------------------------------------------------------- clavier

    fn keyboard(&mut self) {
        let raw = chrome::KEYS.swap(0, Relaxed);
        if self.menu.is_some() || self.options {
            return;
        }
        let ctx = self.ctx.clone();
        let editing = self.tab().rename.is_some() || self.tab().address.is_some() || ctx.text_edit_focused();
        let m = ctx.input(|i| i.modifiers);
        let hit = |mm: Modifiers, k: egui::Key| ctx.input_mut(|i| i.consume_key(mm, k));
        const C: Modifiers = Modifiers::CTRL;
        const CS: Modifiers = Modifiers { ctrl: true, shift: true, ..Modifiers::NONE };
        const A: Modifiers = Modifiers::ALT;
        const N: Modifiers = Modifiers::NONE;
        use egui::Key as K;
        let id = self.tab().id;
        let n = self.tabs.len();
        let mut a: Vec<Act> = vec![];
        // Raccourcis valables meme pendant une saisie. Les combinaisons les plus
        // longues d'abord : consume_key ignore Maj en trop.
        if hit(CS, K::Tab) {
            a.push(Act::Select(self.tabs[(self.active + n - 1) % n].id));
        }
        if hit(C, K::Tab) {
            a.push(Act::Select(self.tabs[(self.active + 1) % n].id));
        }
        if hit(CS, K::D) {
            a.push(Act::Set(Opt::Dual));
        }
        if hit(C, K::Comma) {
            a.push(Act::Settings);
        }
        if hit(N, K::F6) {
            a.push(Act::OtherPane);
        }
        if hit(CS, K::N) {
            a.push(Act::NewFolder);
        }
        for (k, act) in [
            (K::T, Act::Tab(Loc::Home)),
            (K::W, Act::CloseTab(id)),
            (K::N, Act::Window(Some(self.tab().loc.clone()))),
            (K::L, Act::EditAddress),
            (K::F, Act::FocusSearch),
            (K::E, Act::FocusSearch),
        ] {
            if hit(C, k) {
                a.push(act);
            }
        }
        if hit(A, K::D) || hit(N, K::F4) {
            a.push(Act::EditAddress);
        }
        if hit(N, K::F3) {
            a.push(Act::FocusSearch);
        }
        if hit(N, K::F5) {
            a.push(Act::Refresh);
        }
        if hit(N, K::F11) {
            let f = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!f));
        }
        if hit(A, K::ArrowLeft) {
            a.push(Act::Back);
        }
        if hit(A, K::ArrowRight) {
            a.push(Act::Forward);
        }
        if hit(A, K::ArrowUp) {
            a.push(Act::Up);
        }
        if hit(A, K::P) {
            a.push(Act::TogglePane(Pane::Preview));
        }
        if m.ctrl && !m.shift {
            const DIGITS: [K; 9] = [K::Num1, K::Num2, K::Num3, K::Num4, K::Num5, K::Num6, K::Num7, K::Num8, K::Num9];
            for (i, k) in DIGITS.into_iter().enumerate() {
                if hit(C, k) {
                    let j = if i == 8 { n - 1 } else { i };
                    a.extend(self.tabs.get(j).map(|t| Act::Select(t.id)));
                }
            }
        }
        if !editing {
            const MODES: [(K, Mode); 8] = [
                (K::Num1, Mode::Huge),
                (K::Num2, Mode::Large),
                (K::Num3, Mode::Medium),
                (K::Num4, Mode::Small),
                (K::Num5, Mode::List),
                (K::Num6, Mode::Details),
                (K::Num7, Mode::Tiles),
                (K::Num8, Mode::Content),
            ];
            if m.ctrl && m.shift {
                for (k, v) in MODES {
                    if ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key, physical_key, pressed: true, .. } if *key == k || *physical_key == Some(k)))) {
                        a.push(Act::View(v));
                    }
                }
            }
            for (bit, act) in [
                (chrome::K_COPY, Act::Copy),
                (chrome::K_CUT, Act::Cut),
                (chrome::K_PASTE, Act::Paste(None)),
                (chrome::K_DELETE, Act::Delete),
                (chrome::K_SHIFT_DELETE, Act::DeleteForever),
            ] {
                if raw & bit != 0 {
                    a.push(act);
                }
            }
            if hit(C, K::Z) {
                a.push(Act::Undo);
            }
            if hit(C, K::A) {
                a.push(Act::All);
            }
            if hit(A, K::Enter) {
                a.push(Act::Props);
            }
            if hit(C, K::Enter) {
                a.push(Act::OpenTabs);
            }
            if hit(N, K::Enter) {
                a.push(Act::Open);
            }
            if hit(N, K::F2) {
                a.push(Act::Rename);
            }
            if hit(N, K::Backspace) {
                a.push(Act::Back);
            }
            if hit(Modifiers::SHIFT, K::F10) {
                let p = self.tab().focus.and_then(|f| self.item_rect(f)).map_or(pos2(300.0, 200.0), |r| r.center());
                self.context_menu(p);
            }
            if hit(N, K::Escape) {
                if !self.cut.is_empty() {
                    clipboard::clear();
                    self.cut.clear();
                }
                a.push(Act::NoSel);
            }
            self.arrows(m);
            self.type_ahead();
        }
        self.acts.extend(a);
    }

    fn arrows(&mut self, m: Modifiers) {
        use crate::ui::layout::Dir;
        use egui::Key as K;
        let ctx = self.ctx.clone();
        if m.alt {
            return;
        }
        let page = 10usize;
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        let t = self.tab();
        let n = t.view.order.len();
        if n == 0 {
            return;
        }
        let cur = t.focus.and_then(|f| t.order_pos(f));
        // Droite deplie, Gauche replie puis remonte au dossier parent.
        if self.set.tree && t.spec.mode == Mode::Details && t.search.is_none() && !m.ctrl && !m.shift
            && let Some(e) = t.focus.and_then(|f| t.entry(f))
        {
            let open = t.open.contains(&e.path);
            if e.is_dir && (pressed(K::ArrowRight) && !open || pressed(K::ArrowLeft) && open) {
                let a = Act::Expand(e.path.clone());
                return self.acts.push(a);
            }
            if pressed(K::ArrowLeft) {
                if let Some(i) = e.parent.and_then(|p| t.order_pos(p)) {
                    self.select_at(i, m);
                }
                return;
            }
        }
        let step = |d| cur.map_or(0, |c| t.layout.step(c, d));
        let repeat = |d| {
            let mut c = cur.unwrap_or(0);
            for _ in 0..page {
                c = t.layout.step(c, d);
            }
            c
        };
        let to = if pressed(K::ArrowDown) {
            step(Dir::Down)
        } else if pressed(K::ArrowUp) {
            step(Dir::Up)
        } else if pressed(K::ArrowLeft) {
            step(Dir::Left)
        } else if pressed(K::ArrowRight) {
            step(Dir::Right)
        } else if pressed(K::Home) {
            0
        } else if pressed(K::End) {
            n - 1
        } else if pressed(K::PageDown) {
            repeat(Dir::Down)
        } else if pressed(K::PageUp) {
            repeat(Dir::Up)
        } else if pressed(K::Space) && m.ctrl {
            if let Some(f) = t.focus {
                let t = self.tab_mut();
                if !t.sel.remove(&f) {
                    t.sel.insert(f);
                }
            }
            return;
        } else {
            return;
        };
        self.select_at(to, m);
    }

    /// Applique les regles de selection de Windows a l'element en position `to`.
    pub fn select_at(&mut self, to: usize, m: Modifiers) {
        let t = self.tab_mut();
        let Some(&id) = t.view.order.get(to) else { return };
        if m.shift {
            let a = t.anchor.and_then(|a| t.order_pos(a)).unwrap_or(to);
            let (lo, hi) = (a.min(to), a.max(to));
            if !m.ctrl {
                t.sel.clear();
            }
            t.sel.extend(t.view.order[lo..=hi].iter().copied());
            t.anchor = t.view.order.get(a).copied();
        } else if !m.ctrl {
            t.sel = HashSet::from([id]);
            t.anchor = Some(id);
        }
        t.focus = Some(id);
        t.reveal = Some(id);
    }

    fn type_ahead(&mut self) {
        let (txt, now) = self.ctx.input(|i| {
            let s: String = i.events.iter().filter_map(|e| if let Event::Text(s) = e { Some(s.as_str()) } else { None }).collect();
            (s, i.time)
        });
        if txt.is_empty() || txt == " " && self.typed.0.is_empty() || self.ctx.input(|i| i.modifiers.ctrl || i.modifiers.alt) {
            return;
        }
        if now - self.typed.1 > 1.0 {
            self.typed.0.clear();
        }
        self.typed.0.extend(txt.chars().map(fold));
        self.typed.1 = now;
        let q = self.typed.0.clone();
        let same = q.chars().all(|c| Some(c) == q.chars().next());
        let t = self.tab();
        let n = t.view.order.len();
        let cur = t.focus.and_then(|f| t.order_pos(f)).unwrap_or(n.saturating_sub(1));
        let needle: String = if same { q.chars().take(1).collect() } else { q };
        // Repeter une lettre passe au suivant ; un mot en cours reste sur place.
        let from = if same { cur + 1 } else { cur };
        let hit = (0..n).map(|k| (from + k) % n).find(|i| {
            t.entry(t.view.order[*i]).is_some_and(|e| {
                let label = self.label(e);
                let mut name = label.chars().map(fold);
                needle.chars().all(|c| name.next() == Some(c))
            })
        });
        if let Some(i) = hit {
            self.select_at(i, Modifiers::NONE);
        }
    }

    // ------------------------------------------------------------- image

    fn frame(&mut self, ui: &mut Ui) {
        self.poll();
        self.icons.trim();
        if self.last_focus_check.elapsed() > Duration::from_secs(2) && self.ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::WindowFocused(true)))) {
            self.last_focus_check = Instant::now();
            self.retheme();
            self.load_drives();
        }
        if !self.cut.is_empty() && clipboard::sequence() != self.cut_seq {
            self.cut.clear();
        }
        self.live_search();
        if self.sizes.take_drained() && self.set.folder_sizes {
            for i in 0..self.tabs.len() {
                if self.tabs[i].spec.sort == Key::Size && matches!(self.tabs[i].state, Load::Ready) {
                    self.apply_sizes(i);
                    self.reorder(i);
                }
            }
        }
        self.keyboard();
        self.show(ui);
        let ctx = self.ctx.clone();
        if let Some(mut m) = self.menu.take() {
            match m.show(&ctx, &self.t) {
                Some(a) => self.acts.push(a),
                // Une action de l'interface a pu ouvrir un autre menu.
                None if self.menu.is_none() => self.menu = Some(m),
                None => {}
            }
            ctx.request_repaint();
        }
        if self.options {
            self.options_panel(&ctx);
        }
        for a in std::mem::take(&mut self.acts) {
            self.act(a);
            ctx.request_repaint();
        }
        self.freshen();
        self.finish_drag();
        self.persist();
    }

    fn finish_drag(&mut self) {
        let ctx = self.ctx.clone();
        let Some(d) = &self.drag else { return };
        let (down, pos, m) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos(), i.modifiers));
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.drag = None;
            return;
        }
        if !down {
            if let Some(Drag { paths, target: Some((dest, _)), .. }) = self.drag.take() {
                let copy = drop_copies(&paths, &dest, m);
                self.act(Act::Drop { paths, dest, copy });
            }
            return;
        }
        let outside = pos.is_none_or(|p| !ctx.content_rect().expand(2.0).contains(p));
        if outside {
            // Hors de la fenetre : Windows prend le relais (autre application).
            let paths = d.paths.clone();
            self.drag = None;
            dragout::start(paths);
            self.release_pointer = true;
            ctx.request_repaint();
        }
    }

    fn persist(&mut self) {
        let (size, max) = self.ctx.input(|i| (i.viewport().inner_rect.map(|r| r.size()), i.viewport().maximized.unwrap_or(false)));
        self.set.maximized = max;
        if let (Some(s), false) = (size, max) {
            self.set.window = Some((s.x.round(), s.y.round()));
        }
        self.set.tabs = self.tabs.iter().map(|t| t.loc.to_key()).collect();
        self.set.active = self.active;
        if self.set != self.saved && self.save_at.is_none() {
            self.save_at = Some(Instant::now() + Duration::from_millis(700));
            self.ctx.request_repaint_after_secs(0.8);
        }
        if self.closing || self.save_at.is_some_and(|t| t <= Instant::now()) {
            self.save_at = None;
            self.saved = self.set.clone();
            let s = self.saved.clone();
            if self.closing {
                s.save();
            } else {
                self.bg(move |_| s.save());
            }
        }
    }

    /// Une panique pendant une image est consignee puis absorbee ; si elles
    /// s'enchainent, on laisse le superviseur repartir d'un etat neuf.
    fn recover(&mut self) {
        self.faults.retain(|t| t.elapsed() < Duration::from_secs(10));
        self.faults.push(Instant::now());
        if self.faults.len() >= 4 {
            crate::log::write("paniques repetees : redemarrage complet");
            self.set.save();
            std::process::exit(101);
        }
        self.menu = None;
        self.options = false;
        self.drag = None;
        self.acts.clear();
        if self.tabs.is_empty() {
            self.active = 0;
            self.add_tab(Loc::Home);
        }
        self.active = self.active.min(self.tabs.len() - 1);
        let t = self.tab_mut();
        t.rename = None;
        t.address = None;
        t.band = None;
        t.sel.clear();
        t.focus = None;
        t.anchor = None;
        self.toast("Une erreur interne a été interceptée ; vous pouvez continuer.");
        self.ctx.request_repaint();
    }
}

/// Copier ou deplacer ? Meme regle que Windows.
pub fn drop_copies(paths: &[PathBuf], dest: &Path, m: Modifiers) -> bool {
    m.ctrl || !m.shift && !paths.first().is_some_and(|p| same_volume(p, dest))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        FRAME.fetch_add(1, Relaxed);
        #[cfg(feature = "uitest")]
        let begun = Instant::now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.frame(ui)));
        if r.is_err() {
            self.recover();
        }
        #[cfg(feature = "uitest")]
        {
            let (shown, listed) = (!self.tab().view.order.is_empty(), matches!(self.tab().state, Load::Ready));
            self.script.perf.frame(begun.elapsed(), shown, listed, self.icons.pending());
        }
        #[cfg(feature = "uitest")]
        if let Some(a) = self.script.step(&self.ctx.clone()) {
            self.acts.push(a);
        }
    }

    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut RawInput) {
        #[cfg(feature = "uitest")]
        self.script.input(raw);
        if std::mem::take(&mut self.release_pointer) {
            // OLE a avale le relachement du bouton : on le restitue.
            raw.events.push(Event::PointerButton { pos: pos2(-1.0, -1.0), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
            raw.events.push(Event::PointerGone);
        }
    }

    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        self.t.status.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.set.save();
    }
}

/// Archives en cours d'ecriture.
static PACKING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

// ---------------------------------------------------------------- outils

/// Liberer des dizaines de milliers d'elements prend le temps d'une image.
fn discard(e: Arc<Vec<Entry>>) {
    if e.len() > 5000 {
        let _ = std::thread::Builder::new().spawn(move || drop(e));
    }
}

fn strings(p: &[PathBuf]) -> Vec<String> {
    p.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

fn put_sizes(e: &mut [Entry], sizes: &HashMap<PathBuf, u64>) {
    if !sizes.is_empty() {
        for e in e.iter_mut().filter(|e| e.is_dir) {
            e.size = sizes.get(&e.path).copied().unwrap_or(e.size);
        }
    }
}

fn same_name(a: &Path, b: &Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

fn shell_enum(misc: &Mutex<Resilient>, path: &str, secs: u64) -> Vec<ShellItem> {
    let mut w = misc.lock().unwrap_or_else(|e| e.into_inner());
    w.call(&Req::Enum { path: path.into() }, Duration::from_secs(secs)).map(|r| r.0.items).unwrap_or_default()
}

pub fn drive_label(d: &DriveInfo) -> String {
    format!("{} ({})", d.label, d.root.trim_end_matches('\\'))
}

fn drive_entry(d: &DriveInfo) -> Entry {
    Entry { name: drive_label(d), path: d.root.clone().into(), is_dir: true, drive: Some((d.total, d.free)), ..Default::default() }
}

fn shell_entry(i: &ShellItem, section: u8) -> Entry {
    let path = PathBuf::from(&i.path);
    // Le nom du Shell peut masquer l'extension ; on garde le vrai nom de fichier.
    let name = if i.folder { i.name.clone() } else { path.file_name().map_or(i.name.clone(), |n| n.to_string_lossy().into_owned()) };
    Entry { name, path, is_dir: i.folder, section, ..Default::default() }
}

fn describe(p: &Path, e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => format!("Windows ne trouve pas « {} ».\nVérifiez l'orthographe et réessayez.", p.display()),
        PermissionDenied => "Vous ne disposez pas des autorisations nécessaires pour accéder à ce dossier.".into(),
        _ => format!("{} n'est pas accessible.\n{e}", p.display()),
    }
}
