//! Operations sur les fichiers. Elles passent par IFileOperation dans un
//! processus dedie : dialogues de conflit, progression, corbeille et UAC sont
//! ceux de Windows, et une copie en cours survit a la fermeture de l'interface.
use super::host::CREATE_NO_WINDOW;
use super::secure::*;
use super::util::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HRESULT, HSTRING, Interface, PCWSTR, Ref, implement};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Op {
    Copy { src: Vec<String>, dest: String },
    Move { src: Vec<String>, dest: String },
    /// Renommages et annulations de deplacement : (source, chemin final complet).
    Pairs { pairs: Vec<(String, String)> },
    Delete { src: Vec<String>, permanent: bool },
    NewFolder { dir: String, name: String },
    /// Restaure depuis la corbeille ; chemins `$R...` rendus par `Delete`.
    Restore { binned: Vec<String> },
    Open { path: String },
    /// Programme connu (cmd, wt...) ou adresse http(s).
    Run { file: String, dir: String },
    OpenWith { path: String },
    /// Setup deja controle : installe sans question, apres l'accord de Windows.
    Setup { path: String, owner: isize },
    /// Commande nommee du menu contextuel (properties, pintohome...).
    Verb { paths: Vec<String>, verb: String },
    /// Menu contextuel classique complet, en coordonnees ecran.
    Menu { dir: String, paths: Vec<String>, x: i32, y: i32, extended: bool },
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct OpResult {
    pub ok: bool,
    #[serde(default)]
    pub aborted: bool,
    #[serde(default)]
    pub error: Option<String>,
    /// (chemin d'origine, nouveau chemin s'il existe)
    #[serde(default)]
    pub done: Vec<(String, Option<String>)>,
    /// Raccourci vers un dossier : a ouvrir dans l'explorateur.
    #[serde(default)]
    pub navigate: Option<String>,
    /// Commande du menu classique que l'interface doit executer elle-meme.
    #[serde(default)]
    pub verb: Option<String>,
}

impl OpResult {
    fn err(e: impl ToString) -> Self {
        OpResult { error: Some(e.to_string()), ..Default::default() }
    }
}

// ------------------------------------------------------------ cote interface

/// Execute `op` dans un processus enfant et attend son resultat.
/// A appeler hors du fil d'affichage.
pub fn run_isolated(exe: &Path, op: &Op) -> OpResult {
    let child = Command::new(exe)
        .arg("--op")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return OpResult::err(e),
    };
    // Sans cela les dialogues s'ouvriraient derriere notre fenetre.
    unsafe {
        let _ = AllowSetForegroundWindow(child.id());
    }
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(&serde_json::to_vec(op).unwrap_or_default());
    }
    // La reponse tient sur une ligne : le processus peut ensuite rester en vie
    // (fenetre Proprietes ouverte) sans retenir ce fil.
    let mut line = String::new();
    if let Some(o) = child.stdout.take() {
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(o), &mut line);
    }
    if let Ok(r) = serde_json::from_str::<OpResult>(&line) {
        std::thread::spawn(move || child.wait());
        return r;
    }
    let code = child.wait().ok().and_then(|s| s.code());
    crate::log::write(&format!("operation interrompue (code {code:?}) : {op:?}"));
    OpResult::err(format!(
        "L'opération a été interrompue par un composant externe (code {:#X}). L'explorateur n'est pas affecté.",
        code.unwrap_or(0)
    ))
}

// ------------------------------------------------------------- cote enfant

pub fn run_child() -> i32 {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    let Ok(op) = serde_json::from_str::<Op>(&s) else { return 2 };
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    // Certaines commandes travaillent encore apres leur retour : cette
    // reference de fil nous dit quand elles ont fini.
    let mut pending = 0i32;
    let mut tref = None;
    unsafe {
        if SHCreateThreadRef(&mut pending, &mut tref).is_ok()
            && let Some(r) = &tref
        {
            let _ = SHSetThreadRef(r);
        }
    }
    let lingering = matches!(op, Op::Verb { .. } | Op::Menu { .. } | Op::OpenWith { .. });
    let r = execute(op);
    let mut out = std::io::stdout();
    let _ = out.write_all(&serde_json::to_vec(&r).unwrap_or_default());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
    drop(tref);
    if lingering && r.ok && r.verb.is_none() {
        super::menu::pump_until_idle(&pending);
    }
    unsafe {
        let _ = windows::Win32::System::Ole::OleFlushClipboard();
    }
    0
}

fn execute(op: Op) -> OpResult {
    let r = match op {
        Op::Open { path } => open(&path),
        Op::Run { file, dir } => run_program(&file, &dir),
        Op::Setup { path, owner } => run_setup(&path, owner, windows::core::w!("runas")),
        Op::OpenWith { path } => unsafe {
            let h = HSTRING::from(path);
            let info = OPENASINFO { pcszFile: PCWSTR(h.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC };
            // Fermer la boite de dialogue renvoie une erreur sans interet.
            let _ = SHOpenWithDialog(None, &info);
            Ok(OpResult { ok: true, ..Default::default() })
        },
        Op::Verb { paths, verb } => super::menu::invoke_verb(&paths, &verb).map(|_| OpResult { ok: true, ..Default::default() }),
        Op::Menu { dir, paths, x, y, extended } => {
            super::menu::show(&dir, &paths, x, y, extended).map(|verb| OpResult { ok: true, verb, ..Default::default() })
        }
        Op::Restore { binned } => restore(&binned),
        op => file_operation(op),
    };
    r.unwrap_or_else(|e| {
        const CANCELLED: [u32; 3] = [0x8007_04C7, 0x8027_0000, 0x8000_4004];
        if CANCELLED.contains(&(e.code().0 as u32)) {
            OpResult { aborted: true, ..Default::default() }
        } else {
            OpResult::err(e.message())
        }
    })
}

fn item(path: &str) -> windows::core::Result<IShellItem> {
    check_exact(path)?;
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

fn file_operation(op: Op) -> windows::core::Result<OpResult> {
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let done = Rc::new(RefCell::new(Vec::new()));
        let sink: IFileOperationProgressSink = Sink { done: done.clone() }.into();
        let cookie = fo.Advise(&sink)?;
        let base = FOF_ALLOWUNDO | FOFX_SHOWELEVATIONPROMPT | FOF_NOCONFIRMMKDIR;
        match op {
            Op::Copy { src, dest } => {
                // Coller dans le dossier d'origine cree « nom - Copie ».
                let here = src.iter().all(|s| Path::new(s).parent().is_some_and(|p| same_dir(p, Path::new(&dest))));
                fo.SetOperationFlags(if here { base | FOF_RENAMEONCOLLISION | FOFX_PRESERVEFILEEXTENSIONS } else { base })?;
                let d = item(&dest)?;
                for s in &src {
                    fo.CopyItem(&item(s)?, &d, PCWSTR::null(), None)?;
                }
            }
            Op::Move { src, dest } => {
                fo.SetOperationFlags(base)?;
                let d = item(&dest)?;
                for s in &src {
                    fo.MoveItem(&item(s)?, &d, PCWSTR::null(), None)?;
                }
            }
            Op::Pairs { pairs } => {
                fo.SetOperationFlags(base)?;
                for (a, b) in &pairs {
                    let (pa, pb) = (Path::new(a), PathBuf::from(b));
                    let name = HSTRING::from(pb.file_name().unwrap_or_default());
                    let (Some(da), Some(db)) = (pa.parent(), pb.parent()) else { continue };
                    if same_dir(da, db) {
                        fo.RenameItem(&item(a)?, &name, None)?;
                    } else {
                        fo.MoveItem(&item(a)?, &item(&db.to_string_lossy())?, &name, None)?;
                    }
                }
            }
            Op::Delete { src, permanent } => {
                fo.SetOperationFlags(if permanent {
                    // Sans ALLOWUNDO, Windows demande confirmation.
                    FOFX_SHOWELEVATIONPROMPT | FOF_WANTNUKEWARNING
                } else {
                    base | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING
                })?;
                for s in &src {
                    fo.DeleteItem(&item(s)?, None)?;
                }
            }
            Op::NewFolder { dir, name } => {
                fo.SetOperationFlags(base | FOF_RENAMEONCOLLISION)?;
                let attr = windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0;
                fo.NewItem(&item(&dir)?, attr, &HSTRING::from(name), PCWSTR::null(), None)?;
            }
            _ => return Ok(OpResult::err("opération inconnue")),
        }
        let res = fo.PerformOperations();
        let aborted = fo.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false);
        let _ = fo.Unadvise(cookie);
        let done = std::mem::take(&mut *done.borrow_mut());
        if let Err(e) = res
            && !aborted
        {
            return Err(e);
        }
        Ok(OpResult { ok: !aborted || !done.is_empty(), aborted, done, ..Default::default() })
    }
}

/// Releve ce qui a reellement ete fait, pour pouvoir l'annuler ensuite.
#[implement(IFileOperationProgressSink)]
struct Sink {
    done: Rc<RefCell<Vec<(String, Option<String>)>>>,
}

fn path_of(i: Ref<IShellItem>) -> Option<String> {
    let i = i.as_ref()?;
    unsafe { i.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take_pwstr) }
}

impl Sink {
    fn push(&self, hr: HRESULT, src: Option<String>, new: Option<String>) {
        if hr.is_ok()
            && let Ok(mut d) = self.done.try_borrow_mut()
        {
            d.push((src.unwrap_or_default(), new));
        }
    }
}

type R = windows::core::Result<()>;
type I<'a> = Ref<'a, IShellItem>;

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> R {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> R {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: I, _: &PCWSTR) -> R {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, i: I, _: &PCWSTR, hr: HRESULT, new: I) -> R {
        self.push(hr, path_of(i), path_of(new));
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: I, _: I, _: &PCWSTR) -> R {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, i: I, _: I, _: &PCWSTR, hr: HRESULT, new: I) -> R {
        let new = path_of(new);
        if new.is_some() {
            self.push(hr, path_of(i), new);
        }
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: I, _: I, _: &PCWSTR) -> R {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, i: I, _: I, _: &PCWSTR, hr: HRESULT, new: I) -> R {
        let new = path_of(new);
        if new.is_some() {
            self.push(hr, path_of(i), new);
        }
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: I) -> R {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, i: I, hr: HRESULT, new: I) -> R {
        self.push(hr, path_of(i), path_of(new));
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: I, _: &PCWSTR) -> R {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: I, _: &PCWSTR, _: &PCWSTR, _: u32, hr: HRESULT, new: I) -> R {
        self.push(hr, None, path_of(new));
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> R {
        Ok(())
    }
    fn ResetTimer(&self) -> R {
        Ok(())
    }
    fn PauseTimer(&self) -> R {
        Ok(())
    }
    fn ResumeTimer(&self) -> R {
        Ok(())
    }
}

/// Retrouve dans la corbeille les fichiers `$R...` et les restaure.
fn restore(binned: &[String]) -> windows::core::Result<OpResult> {
    let want: Vec<String> = binned.iter().map(|s| s.to_lowercase()).collect();
    let mut done = Vec::new();
    unsafe {
        let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let en: IEnumShellItems = bin.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            let mut n = 0;
            if en.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = one[0].take() else { break };
            let p = it.GetDisplayName(SIGDN_FILESYSPATH).or_else(|_| it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)).map(take_pwstr);
            let Ok(p) = p else { continue };
            if want.contains(&p.to_lowercase()) {
                let cm: IContextMenu = it.BindToHandler(None, &BHID_SFUIObject)?;
                super::menu::invoke(&cm, "undelete")?;
                done.push((p, None));
            }
        }
    }
    Ok(OpResult {
        ok: !done.is_empty(),
        error: done.is_empty().then(|| "Élément introuvable dans la Corbeille.".into()),
        done,
        ..Default::default()
    })
}

fn open(path: &str) -> windows::core::Result<OpResult> {
    if path.to_lowercase().ends_with(".lnk")
        && let Some(t) = link_target(path)
        && Path::new(&t).is_dir()
    {
        return Ok(OpResult { ok: true, navigate: Some(t), ..Default::default() });
    }
    if is_disguised(name_of(path)) && !confirm_disguised(name_of(path)) {
        return Ok(OpResult { aborted: true, ..Default::default() });
    }
    open_item(path)?;
    Ok(OpResult { ok: true, ..Default::default() })
}

fn link_target(path: &str) -> Option<String> {
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
        let f: IPersistFile = l.cast().ok()?;
        f.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        l.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|c| *c == 0)?;
        (n > 0).then(|| expand_env(&String::from_utf16_lossy(&buf[..n])))
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// L'Explorateur ouvrirait « facture.pdf.exe » sans un mot.
fn confirm_disguised(name: &str) -> bool {
    let ext = ext_of(name).to_uppercase();
    let msg = format!(
        "« {} » se fait passer pour un document, mais c'est un fichier {ext} : l'ouvrir peut exécuter un programme.\n\nL'ouvrir quand même ?",
        visible_name(name)
    );
    unsafe { MessageBoxW(None, &HSTRING::from(msg), windows::core::w!("Fichier trompeur"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND) == IDYES }
}

fn run_program(file: &str, dir: &str) -> windows::core::Result<OpResult> {
    let web = file.starts_with("http://") || file.starts_with("https://");
    let target = if web { Some(file.to_string()) } else { program_path(file).map(|p| p.to_string_lossy().into_owned()) };
    let Some(target) = target else { return Ok(OpResult::err("Ce programme n'est pas installé.")) };
    // Le dossier passe par le repertoire de travail, jamais par la ligne de
    // commande : `wt` y lirait un « ; » comme une commande de plus.
    let args = if file == "wt" && target.ends_with("wt.exe") { "-d ." } else { "" };
    let (f, a, d) = (HSTRING::from(target), HSTRING::from(args), HSTRING::from(dir));
    let mut i = SHELLEXECUTEINFOW {
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: if args.is_empty() { PCWSTR::null() } else { PCWSTR(a.as_ptr()) },
        lpDirectory: if dir.is_empty() { PCWSTR::null() } else { PCWSTR(d.as_ptr()) },
        ..Default::default()
    };
    execute_info(&mut i)
}

/// Lance le setup et attend son verdict.
fn run_setup(path: &str, owner: isize, verb: PCWSTR) -> windows::core::Result<OpResult> {
    use windows::Win32::Foundation::{CloseHandle, HWND};
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    check_exact(path)?;
    let f = HSTRING::from(path);
    let mut i = SHELLEXECUTEINFOW {
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND(owner as *mut _),
        lpVerb: verb,
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: windows::core::w!("/S"),
        ..Default::default()
    };
    execute_info(&mut i)?;
    let mut code = 1;
    unsafe {
        if !i.hProcess.is_invalid() {
            WaitForSingleObject(i.hProcess, INFINITE);
            let _ = GetExitCodeProcess(i.hProcess, &mut code);
            let _ = CloseHandle(i.hProcess);
        }
    }
    Ok(if code == 0 { OpResult { ok: true, ..Default::default() } } else { OpResult::err("L'installation a échoué ; votre version actuelle reste en place.") })
}

/// Ouvre l'element par son identite dans le Shell et non par son nom : Windows
/// completerait un nom sans extension et lancerait « rapport.exe ».
fn open_item(path: &str) -> windows::core::Result<()> {
    check_exact(path)?;
    let dir = HSTRING::from(Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    unsafe {
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(path), None, &mut pidl, 0, None)?;
        let mut i = SHELLEXECUTEINFOW {
            fMask: SEE_MASK_INVOKEIDLIST,
            lpIDList: pidl as *mut _,
            lpDirectory: if dir.is_empty() { PCWSTR::null() } else { PCWSTR(dir.as_ptr()) },
            ..Default::default()
        };
        let r = execute_info(&mut i);
        CoTaskMemFree(Some(pidl as *const _));
        r.map(|_| ())
    }
}

fn execute_info(i: &mut SHELLEXECUTEINFOW) -> windows::core::Result<OpResult> {
    i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    // Jamais SEE_MASK_NOZONECHECKS : l'avertissement « venu d'Internet » compte.
    i.fMask |= SEE_MASK_NOASYNC;
    i.nShow = SW_SHOWNORMAL.0;
    match unsafe { ShellExecuteExW(i) } {
        // Windows a deja affiche le message d'erreur a l'utilisateur.
        Err(e) if e.code().0 as u32 == 0x8007_0483 => Ok(OpResult { ok: true, ..Default::default() }),
        r => r.map(|_| OpResult { ok: true, ..Default::default() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sans droits eleves ici : seul le verdict du setup est essaye.
    #[test]
    fn setup_verdict() {
        let run = |p: &Path| run_setup(&p.to_string_lossy(), 0, windows::core::w!("open")).unwrap();
        // « /S » ne designe aucun test : ce programme finit par 0.
        assert!(run(&std::env::current_exe().unwrap()).ok);
        let bad = run(&system32().join("where.exe"));
        assert!(!bad.ok && !bad.aborted && bad.error.is_some());
    }
}
