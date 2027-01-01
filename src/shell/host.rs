//! Cote interface : file d'attente vers les processus `worker`, avec delai
//! maximal et remplacement automatique d'un processus mort ou bloque.
use super::proto::*;
use std::io::{BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL: u32 = 0x0000_4000;

/// Numero de la derniere image affichee ; sert a abandonner les demandes
/// d'icones sorties de l'ecran.
pub static FRAME: AtomicU64 = AtomicU64::new(0);

pub struct Worker {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<(Reply, Vec<u8>)>,
    _jail: super::secure::Jail,
}

impl Worker {
    /// Processus cloisonne, seul a toucher les fichiers de l'utilisateur.
    pub fn spawn(exe: &std::path::Path) -> std::io::Result<Self> {
        Self::start(exe, "--worker")
    }

    /// Droits normaux, mais n'accepte que des extensions : les associations
    /// des applications du Store sont invisibles depuis la cloison.
    pub fn spawn_types(exe: &std::path::Path) -> std::io::Result<Self> {
        Self::start(exe, "--types")
    }

    fn start(exe: &std::path::Path, role: &str) -> std::io::Result<Self> {
        let mut child = Command::new(exe)
            .arg(role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL)
            .spawn()?;
        // Le processus attend sa premiere demande : il est enclos avant d'agir.
        let jail = match super::secure::Jail::around(HANDLE(child.as_raw_handle())) {
            Ok(j) => j,
            Err(e) => {
                let _ = child.kill();
                return Err(std::io::Error::other(e.to_string()));
            }
        };
        let pipes = child.stdin.take().zip(child.stdout.take());
        let Some((stdin, stdout)) = pipes else {
            let _ = child.kill();
            return Err(std::io::ErrorKind::BrokenPipe.into());
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Ok(m) = read_reply(&mut r) {
                if tx.send(m).is_err() {
                    break;
                }
            }
        });
        Ok(Worker { child, stdin, rx, _jail: jail })
    }

    pub fn process(&self) -> HANDLE {
        HANDLE(self.child.as_raw_handle())
    }

    pub fn call(&mut self, req: &Req, timeout: Duration) -> Result<(Reply, Vec<u8>), &'static str> {
        let mut line = serde_json::to_vec(req).map_err(|_| "requete invalide")?;
        line.push(b'\n');
        self.stdin.write_all(&line).and_then(|_| self.stdin.flush()).map_err(|_| "processus termine")?;
        self.rx.recv_timeout(timeout).map_err(|e| match e {
            RecvTimeoutError::Timeout => "delai depasse",
            RecvTimeoutError::Disconnected => "processus termine",
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Le processus cloisonne, ou celui des types de fichiers.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Files,
    Types,
}

static EARLY: Mutex<Vec<(Kind, std::thread::JoinHandle<Option<Worker>>)>> = Mutex::new(Vec::new());

/// Lance des processus pendant que la fenetre se cree ; une premiere demande
/// leur fait charger le Shell. `Resilient` les prend ensuite a son compte.
pub fn start_early(kinds: &[Kind]) {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut g = EARLY.lock().unwrap_or_else(|e| e.into_inner());
    for k in kinds.iter().copied() {
        let exe = exe.clone();
        let t = std::thread::Builder::new().spawn(move || {
            let mut w = if k == Kind::Types { Worker::spawn_types(&exe) } else { Worker::spawn(&exe) }.ok()?;
            let req = if k == Kind::Types { Req::Ext { ext: "txt".into(), size: 16 } } else { Req::Icon { path: super::secure::system32().to_string_lossy().into(), size: 16, dir: true } };
            w.call(&req, Duration::from_secs(5)).ok().map(|_| w)
        });
        g.extend(t.ok().map(|t| (k, t)));
    }
}

fn take_early(kind: Kind) -> Option<Worker> {
    let t = {
        let mut g = EARLY.lock().unwrap_or_else(|e| e.into_inner());
        let i = g.iter().position(|x| x.0 == kind)?;
        g.remove(i).1
    };
    t.join().ok().flatten()
}

/// Garde un `Worker` vivant : apres un echec le suivant repart de zero.
pub struct Resilient {
    exe: std::path::PathBuf,
    /// Le cloisonne, puis celui des types de fichiers.
    w: [Option<Worker>; 2],
    failures: u32,
    /// Le dernier processus n'a pas pu etre lance du tout.
    pub down: bool,
}

impl Resilient {
    pub fn new(exe: std::path::PathBuf) -> Self {
        Resilient { exe, w: [None, None], failures: 0, down: false }
    }

    /// Lance le processus d'avance : la premiere icone n'attendra pas.
    pub fn warm(&mut self, kind: Kind) -> bool {
        let k = kind as usize;
        if self.w[k].is_some() {
            return true;
        }
        if self.failures > 3 {
            // Echecs en serie : on espace les relances sans jamais renoncer.
            std::thread::sleep(Duration::from_millis(200 * self.failures.min(10) as u64));
        }
        if let Some(w) = take_early(kind) {
            self.w[k] = Some(w);
            self.down = false;
            return true;
        }
        match if kind == Kind::Types { Worker::spawn_types(&self.exe) } else { Worker::spawn(&self.exe) } {
            Ok(w) => self.w[k] = Some(w),
            Err(e) => {
                self.failures += 1;
                crate::log::write(&format!("worker non lance : {e}"));
            }
        }
        self.down = self.w[k].is_none();
        !self.down
    }

    pub fn call(&mut self, req: &Req, timeout: Duration) -> Option<(Reply, Vec<u8>)> {
        let kind = if matches!(req, Req::Ext { .. }) { Kind::Types } else { Kind::Files };
        let k = kind as usize;
        if !self.warm(kind) {
            return None;
        }
        match self.w[k].as_mut()?.call(req, timeout) {
            Ok(r) => {
                self.failures = 0;
                Some(r)
            }
            Err(e) => {
                crate::log::write(&format!("worker remplace ({e}) sur {req:?}"));
                self.w[k] = None;
                self.failures += 1;
                None
            }
        }
    }
}

pub struct Job<K> {
    pub key: K,
    pub req: Req,
    /// Derniere image ou l'element etait visible ; None = jamais abandonne.
    pub wanted: Option<Arc<AtomicU64>>,
}

pub enum Done<K> {
    Ok(K, Reply, Vec<u8>),
    Failed(K),
    Dropped(K),
    /// Aucun processus disponible : a redemander.
    Lost(K),
}

type Queue<K> = Arc<(Mutex<Vec<Job<K>>>, Condvar)>;

pub struct Pool<K> {
    q: Queue<K>,
}

impl<K: Send + 'static> Pool<K> {
    pub fn new(n: usize, timeout: Duration, warm: Option<Kind>, sink: impl Fn(Done<K>) + Send + Clone + 'static) -> Self {
        let q: Queue<K> = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        let exe = std::env::current_exe().unwrap_or_default();
        for _ in 0..n {
            let (q, sink, exe) = (q.clone(), sink.clone(), exe.clone());
            let _ = std::thread::Builder::new().spawn(move || {
                let mut w = Resilient::new(exe);
                if let Some(k) = warm {
                    w.warm(k);
                }
                loop {
                    let job = {
                        let mut g = q.0.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            // Le plus recent d'abord : c'est ce qui est a l'ecran.
                            if let Some(j) = g.pop() {
                                break j;
                            }
                            g = q.1.wait(g).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    if let Some(s) = &job.wanted
                        && s.load(Ordering::Relaxed) + 5 < FRAME.load(Ordering::Relaxed)
                    {
                        sink(Done::Dropped(job.key));
                        continue;
                    }
                    sink(match w.call(&job.req, timeout) {
                        Some((r, d)) if r.ok => Done::Ok(job.key, r, d),
                        None if w.down => Done::Lost(job.key),
                        _ => Done::Failed(job.key),
                    });
                }
            });
        }
        Pool { q }
    }

    pub fn push(&self, job: Job<K>) {
        self.q.0.lock().unwrap_or_else(|e| e.into_inner()).push(job);
        self.q.1.notify_one();
    }
}
