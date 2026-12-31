//! Processus enfant qui dialogue avec le Shell : icones, miniatures,
//! dossiers virtuels. S'il plante ou se bloque, `host` le remplace.
use super::proto::*;
use super::secure::*;
use super::util::*;
use std::io::{BufRead, stdin, stdout};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use std::path::Path;
use windows::core::{HSTRING, Interface, PCWSTR, implement};

type Image = (u32, u32, Vec<u8>);

/// `types` : droits normaux, mais ne repond qu'a `Req::Ext`, sans ouvrir de fichier.
pub fn run(types: bool) -> i32 {
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
    // Avant de lire la moindre demande. Sans cloison, pas de travail.
    if let Err(e) = super::secure::sandbox_self(!types) {
        crate::log::write(&format!("cloisonnement impossible : {e}"));
        return 3;
    }
    let (tx, rx) = std::sync::mpsc::channel::<Req>();
    // Fil separe : si l'interface disparait on sort, meme en pleine miniature.
    std::thread::spawn(move || {
        for line in stdin().lock().lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str(&line) {
                Ok(r) => {
                    if tx.send(r).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        std::process::exit(0);
    });
    let mut out = stdout().lock();
    while let Ok(req) = rx.recv() {
        let (reply, data) = std::panic::catch_unwind(|| if types && !matches!(req, Req::Ext { .. }) { Default::default() } else { handle(req) }).unwrap_or_default();
        if write_reply(&mut out, reply, &data).is_err() {
            break;
        }
    }
    0
}

fn handle(req: Req) -> (Reply, Vec<u8>) {
    match req {
        Req::Icon { path, size, dir } => {
            let mut r = Reply::default();
            r.type_name = type_name(&path, dir);
            let ok = safe_to_touch(&path, dir);
            let img = if ok {
                r.display = display_name(&path);
                shell_image(&path, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            } else if dir {
                None
            } else {
                ext_image(&ext_of(&path), size)
            };
            let img = img.or_else(|| generic_icon(&path, size, dir));
            with_image(r, img)
        }
        Req::Ext { ext, size } => {
            let ext: String = ext.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '.') && !c.is_control()).take(64).collect();
            let name = format!("a.{ext}");
            let r = Reply { type_name: type_name(&name, false), ..Default::default() };
            with_image(r, ext_image(&ext, size).or_else(|| generic_icon(&name, size, false)))
        }
        Req::Thumb { path, size, cache_only } => {
            // `is_dir` suivrait un lien : on ne le demande qu'apres `leads_away`.
            if leads_away(Path::new(&path)) || !safe_to_thumbnail(&path, Path::new(&path).is_dir()) {
                return Default::default();
            }
            // Sans miniature, l'icone du type vient du processus `--types`.
            let mut f = if Path::new(&path).is_dir() { SIIGBF_RESIZETOFIT } else { SIIGBF_THUMBNAILONLY };
            if cache_only {
                f |= SIIGBF_INCACHEONLY;
            }
            with_image(Reply::default(), shell_image(&path, size, f))
        }
        Req::Enum { path } => match enumerate(&path) {
            Ok(items) => (Reply { ok: true, items, ..Default::default() }, vec![]),
            Err(_) => Default::default(),
        },
        Req::Crash => std::process::abort(),
        Req::Hang => loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
        },
    }
}

fn with_image(mut r: Reply, img: Option<Image>) -> (Reply, Vec<u8>) {
    match img {
        Some((w, h, d)) => {
            r.ok = true;
            r.w = w;
            r.h = h;
            (r, d)
        }
        None => (r, vec![]),
    }
}

fn shell_image(path: &str, size: u32, flags: SIIGBF) -> Option<Image> {
    unsafe { image_of(SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?, size, flags) }
}

/// Decrit au Shell un fichier qui n'existe pas, pour qu'il n'ouvre rien.
#[implement(IFileSystemBindData)]
struct Fake;
impl IFileSystemBindData_Impl for Fake_Impl {
    fn SetFindData(&self, _: *const WIN32_FIND_DATAW) -> windows::core::Result<()> {
        Ok(())
    }
    fn GetFindData(&self, p: *mut WIN32_FIND_DATAW) -> windows::core::Result<()> {
        if !p.is_null() {
            unsafe { p.write(WIN32_FIND_DATAW { dwFileAttributes: FILE_ATTRIBUTE_NORMAL.0, ..Default::default() }) };
        }
        Ok(())
    }
}

fn ext_image(ext: &str, size: u32) -> Option<Image> {
    unsafe {
        let bc = CreateBindCtx(0).ok()?;
        let fake: IFileSystemBindData = Fake.into();
        bc.RegisterObjectParam(STR_FILE_SYS_BIND_DATA, &fake).ok()?;
        let name = HSTRING::from(format!("C:\\a.{ext}"));
        image_of(SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), &bc).ok()?, size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
    }
}

unsafe fn image_of(f: IShellItemImageFactory, size: u32, flags: SIIGBF) -> Option<Image> {
    let size = size.clamp(8, 1024) as i32;
    unsafe {
        let hbm = f.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let img = bitmap_rgba(hbm);
        let _ = DeleteObject(hbm.into());
        img
    }
}

/// Icone d'apres la seule extension, sans que le fichier ait a etre lisible.
fn generic_icon(path: &str, size: u32, dir: bool) -> Option<Image> {
    let mut info = SHFILEINFOW::default();
    let attr = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    unsafe {
        SHGetFileInfoW(&HSTRING::from(path), attr, Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES);
        let which = match size {
            0..=16 => SHIL_SMALL,
            17..=32 => SHIL_LARGE,
            33..=48 => SHIL_EXTRALARGE,
            _ => SHIL_JUMBO,
        };
        let list: windows::Win32::UI::Controls::IImageList = SHGetImageList(which as i32).ok()?;
        let icon = list.GetIcon(info.iIcon, windows::Win32::UI::Controls::ILD_TRANSPARENT.0).ok()?;
        let mut ii = ICONINFO::default();
        let ok = GetIconInfo(icon, &mut ii).is_ok();
        let img = if ok { bitmap_rgba(ii.hbmColor) } else { None };
        if ok {
            let _ = DeleteObject(ii.hbmColor.into());
            let _ = DeleteObject(ii.hbmMask.into());
        }
        let _ = DestroyIcon(icon);
        img.map(premultiply)
    }
}

/// Les icones ont un alpha direct, l'interface attend un alpha premultiplie.
fn premultiply((w, h, mut d): Image) -> Image {
    for p in d.chunks_exact_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = (*c as u32 * a / 255) as u8;
        }
    }
    (w, h, d)
}

unsafe fn bitmap_rgba(hbm: HBITMAP) -> Option<Image> {
    let mut bm = BITMAP::default();
    if unsafe { GetObjectW(hbm.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) } == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 || w > 2048 || h > 2048 {
        return None;
    }
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    unsafe {
        let dc = CreateCompatibleDC(None);
        let n = GetDIBits(dc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if n == 0 {
            return None;
        }
    }
    let opaque = buf.chunks_exact(4).all(|p| p[3] == 0);
    for p in buf.chunks_exact_mut(4) {
        p.swap(0, 2);
        if opaque {
            p[3] = 255;
        }
    }
    Some((w as u32, h as u32, buf))
}

fn type_name(path: &str, dir: bool) -> Option<String> {
    let mut info = SHFILEINFOW::default();
    let attr = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    unsafe {
        SHGetFileInfoW(&HSTRING::from(path), attr, Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    }
    let n = info.szTypeName.iter().position(|c| *c == 0).unwrap_or(0);
    (n > 0).then(|| String::from_utf16_lossy(&info.szTypeName[..n]))
}

fn display_name(path: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(take_pwstr)
    }
}

fn enumerate(path: &str) -> windows::core::Result<Vec<ShellItem>> {
    const MAX: usize = 5000;
    let mut out = Vec::new();
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let en: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut pinned_key = Default::default();
        let has_key = PSGetPropertyKeyFromName(&HSTRING::from("System.Home.IsPinned"), &mut pinned_key).is_ok();
        while out.len() < MAX {
            let mut one = [None];
            let mut n = 0;
            if en.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = one[0].take() else { break };
            let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_pwstr).unwrap_or_default();
            let path = it
                .GetDisplayName(SIGDN_FILESYSPATH)
                .or_else(|_| it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))
                .map(take_pwstr)
                .unwrap_or_default();
            let attrs = it.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM).unwrap_or_default();
            let pinned = has_key
                && it.cast::<IShellItem2>().ok().and_then(|i| i.GetBool(&pinned_key).ok()).map(|b| b.as_bool()).unwrap_or(false);
            // Un .zip est a la fois dossier et flux : on le traite en fichier.
            let folder = attrs.contains(SFGAO_FOLDER) && !attrs.contains(SFGAO_STREAM);
            if !path.is_empty() {
                out.push(ShellItem { name, path, folder, pinned });
            }
        }
    }
    Ok(out)
}
