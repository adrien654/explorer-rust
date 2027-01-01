//! Mise a jour, seulement quand l'utilisateur la demande. Le setup vient de la
//! page GitHub du projet, en HTTPS ; son empreinte est controlee, puis le
//! fichier reste verrouille jusqu'a la fin de l'installation.
use serde::Deserialize;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, w};

const REPO: &str = "adrien654/explorer-rust";
const SETUP: &str = "Explorateur-RS-Setup.exe";
const MAX_REPLY: usize = 1 << 20;
const MAX_SETUP: usize = 200 << 20;
const PATIENCE: Duration = Duration::from_secs(15 * 60);

type Version = [u32; 3];
type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    version: Version,
    size: usize,
    sha256: [u8; 32],
}

/// Etat montre dans les Parametres.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Idle,
    Checking,
    Latest,
    Ready(Release),
    /// Pourcentage recu.
    Loading(u8),
    Installing,
    Failed(String),
}

fn text(v: Version) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

/// « 1.2.3 » et rien d'autre : cette valeur entre dans une adresse.
fn parse_version(s: &str) -> Option<Version> {
    let v: Vec<u32> = s.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let v: Version = v.try_into().ok()?;
    (text(v) == s).then_some(v)
}

pub fn current() -> String {
    #[cfg(feature = "uitest")]
    if let Ok(v) = std::env::var("EXPLORER_RS_VERSION") {
        return v;
    }
    env!("CARGO_PKG_VERSION").into()
}

impl Release {
    pub fn version(&self) -> String {
        text(self.version)
    }

    /// Lit la reponse de GitHub. `None` : rien de plus recent que `current`.
    fn read(json: &[u8], current: &str) -> Res<Option<Release>> {
        #[derive(Deserialize)]
        struct Reply {
            tag_name: String,
            assets: Vec<Asset>,
        }
        #[derive(Deserialize)]
        struct Asset {
            name: String,
            size: usize,
            digest: Option<String>,
        }
        const ODD: &str = "Réponse de GitHub incompréhensible.";
        let r: Reply = serde_json::from_slice(json).map_err(|_| ODD)?;
        let version = r.tag_name.strip_prefix('v').and_then(parse_version).ok_or(ODD)?;
        // Jamais de retour a une version plus ancienne.
        if version <= parse_version(current).ok_or(ODD)? {
            return Ok(None);
        }
        let a = r.assets.into_iter().find(|a| a.name == SETUP).ok_or("Le setup de la nouvelle version n'est pas encore en ligne.")?;
        let sha256 = a.digest.as_deref().and_then(|d| unhex(d.strip_prefix("sha256:")?)).ok_or("GitHub ne donne pas l'empreinte du setup : mise à jour refusée.")?;
        if a.size == 0 || a.size > MAX_SETUP {
            return Err("Taille du setup anormale : mise à jour refusée.".into());
        }
        Ok(Some(Release { version, size: a.size, sha256 }))
    }
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

fn sha256(b: &[u8]) -> Res<[u8; 32]> {
    let mut out = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut out) }.ok().map_err(|e| e.message())?;
    Ok(out)
}

pub fn check() -> Res<Option<Release>> {
    let b = get("api.github.com", &format!("/repos/{REPO}/releases/latest"), MAX_REPLY, &|_| {})?;
    Release::read(&b, &current())
}

/// Setup controle. Tant qu'il existe, personne ne peut modifier, remplacer ni
/// supprimer le fichier ; il est efface ensuite.
pub struct Setup {
    path: PathBuf,
    lock: Option<std::fs::File>,
}

impl Setup {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn store(dir: &Path, data: &[u8], r: &Release) -> Res<Setup> {
        const SHARE_READ: u32 = 1;
        let err = |e: std::io::Error| format!("Enregistrement du setup : {e}");
        std::fs::create_dir_all(dir).map_err(err)?;
        let path = dir.join(SETUP);
        let _ = std::fs::remove_file(&path);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(err)?;
        let mut s = Setup { path, lock: None };
        f.write_all(data).and_then(|_| f.sync_all()).map_err(err)?;
        drop(f);
        // On verrouille d'abord, on controle ensuite ce qui est sur le disque.
        let mut f = std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ).open(&s.path).map_err(err)?;
        let mut b = Vec::with_capacity(r.size);
        (&mut f).take(r.size as u64 + 1).read_to_end(&mut b).map_err(err)?;
        s.lock = Some(f);
        if b.len() != r.size || sha256(&b)? != r.sha256 {
            return Err("Le fichier reçu n'est pas celui publié : rien n'a été installé.".into());
        }
        Ok(s)
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.lock = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn fetch(r: &Release, progress: &dyn Fn(u8)) -> Res<Setup> {
    // Adresse construite ici : celle de la reponse n'est pas utilisee.
    let path = format!("/{REPO}/releases/download/v{}/{SETUP}", r.version());
    let b = get("github.com", &path, r.size, progress)?;
    Setup::store(&crate::log::data_dir().join("maj"), &b, r)
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Res<Handle> {
        if h.is_null() { Err(net(windows::core::Error::from_thread())) } else { Ok(Handle(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn net(e: windows::core::Error) -> String {
    crate::log::write(&format!("mise a jour : {e}"));
    match e.code().0 as u32 & 0xFFFF {
        12175 | 12037 | 12038 | 12045 | 12057 | 12169 | 12170 | 12179 => "Connexion à GitHub non sûre : mise à jour refusée.".into(),
        12002 | 12007 | 12029 | 12030 => "GitHub est injoignable. Vérifiez votre connexion.".into(),
        c => format!("Connexion à GitHub impossible (erreur {c})."),
    }
}

/// Telecharge en HTTPS avec les composants de Windows : ses certificats, son
/// proxy. Rien n'est envoye d'autre que la demande elle-meme.
fn get(host: &str, path: &str, max: usize, progress: &dyn Fn(u8)) -> Res<Vec<u8>> {
    let start = Instant::now();
    unsafe {
        let session = Handle::new(WinHttpOpen(w!("ExplorateurRS"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 20_000).map_err(net)?;
        let tls = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        WinHttpSetOption(Some(session.0), WINHTTP_OPTION_SECURE_PROTOCOLS, Some(&tls.to_ne_bytes())).map_err(net)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let req = Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        // Ne jamais repondre avec le compte Windows a qui le demanderait.
        WinHttpSetOption(Some(req.0), WINHTTP_OPTION_AUTOLOGON_POLICY, Some(&WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH.to_ne_bytes())).map_err(net)?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(net)?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(net)?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut _), &mut n, std::ptr::null_mut()).map_err(net)?;
        match code {
            200 => {}
            403 | 429 => return Err("GitHub reçoit trop de demandes. Réessayez dans une heure.".into()),
            c => return Err(format!("GitHub a répondu par l'erreur {c}.")),
        }
        let (mut out, mut b, mut shown) = (Vec::new(), vec![0u8; 64 * 1024], 0);
        loop {
            let mut n = 0;
            WinHttpReadData(req.0, b.as_mut_ptr() as *mut _, b.len() as u32, &mut n).map_err(net)?;
            if n == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&b[..n as usize]);
            if out.len() > max {
                return Err("GitHub a envoyé plus de données que prévu : mise à jour refusée.".into());
            }
            if start.elapsed() > PATIENCE {
                return Err("Téléchargement trop long : réessayez plus tard.".into());
            }
            let pc = (out.len() * 100 / max) as u8;
            if pc != shown {
                shown = pc;
                progress(pc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn reply(tag: &str, name: &str, size: usize, digest: &str) -> Vec<u8> {
        format!(r#"{{"tag_name":"{tag}","autre":1,"assets":[{{"name":"{name}","size":{size},"digest":{digest}}}]}}"#).into_bytes()
    }

    #[test]
    fn only_newer_versions() {
        let d = format!("\"sha256:{ABC}\"");
        let read = |tag: &str| Release::read(&reply(tag, SETUP, 3, &d), "1.9.2");
        assert_eq!(read("v1.10.0").unwrap().unwrap().version(), "1.10.0");
        for old in ["v1.9.2", "v1.9.1", "v0.99.99"] {
            assert_eq!(read(old), Ok(None), "{old}");
        }
        for odd in ["2.0.0", "v2.0", "v2.0.0.0", "v2.0.0/../x", "v+2.0.0", "v02.0.0", "v2.0.0-beta", ""] {
            assert!(read(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn refuses_doubtful_replies() {
        let d = format!("\"sha256:{ABC}\"");
        for r in [
            reply("v2.0.0", "autre.exe", 3, &d),
            reply("v2.0.0", SETUP, 0, &d),
            reply("v2.0.0", SETUP, MAX_SETUP + 1, &d),
            reply("v2.0.0", SETUP, 3, "null"),
            reply("v2.0.0", SETUP, 3, "\"md5:00\""),
            reply("v2.0.0", SETUP, 3, &format!("\"sha256:{}é\"", &ABC[2..])),
            b"<html>".to_vec(),
        ] {
            assert!(Release::read(&r, "1.0.0").is_err(), "{}", String::from_utf8_lossy(&r));
        }
    }

    #[test]
    fn setup_is_checked_then_locked() {
        let d = std::env::temp_dir().join(format!("explorer-rs-maj-{}", std::process::id()));
        let r = Release { version: [2, 0, 0], size: 3, sha256: unhex(ABC).unwrap() };
        for bad in [&b"abd"[..], b"ab", b"abcd", b""] {
            assert!(Setup::store(&d, bad, &r).is_err());
            assert!(!d.join(SETUP).exists(), "un fichier refuse ne reste pas");
        }
        let s = Setup::store(&d, b"abc", &r).unwrap();
        let p = s.path().to_path_buf();
        assert!(std::fs::write(&p, "piege").is_err());
        assert!(std::fs::remove_file(&p).is_err());
        assert!(std::fs::rename(&p, d.join("x")).is_err());
        assert!(std::fs::rename(&d, d.with_extension("x")).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"abc");
        drop(s);
        assert!(!p.exists());
        std::fs::remove_dir(&d).unwrap();
    }

    /// Contacte GitHub : a lancer a la main.
    #[test]
    #[ignore]
    fn real_release() {
        let b = get("api.github.com", &format!("/repos/{REPO}/releases/latest"), MAX_REPLY, &|_| {}).unwrap();
        let r = Release::read(&b, "0.0.1").unwrap().unwrap();
        let b = get("github.com", &format!("/{REPO}/releases/download/v{}/{SETUP}", r.version()), r.size, &|_| {}).unwrap();
        let d = std::env::temp_dir().join(format!("explorer-rs-vrai-{}", std::process::id()));
        drop(Setup::store(&d, &b, &r).unwrap());
        std::fs::remove_dir(&d).unwrap();
        assert!(get("github.com", "/adrien654/n-existe-pas-du-tout", 1 << 20, &|_| {}).unwrap_err().contains("404"));
        for bad in ["expired.badssl.com", "wrong.host.badssl.com", "self-signed.badssl.com"] {
            assert!(get(bad, "/", 1 << 20, &|_| {}).unwrap_err().contains("non sûre"), "{bad}");
        }
    }
}
