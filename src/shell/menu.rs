//! Menu contextuel classique (« Afficher d'autres options »).
//! S'execute uniquement dans le processus enfant de `ops`.
use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, PCSTR, PCWSTR, PSTR, w};

/// Absent des liaisons `windows`.
const CMIC_UNICODE: u32 = 0x4000;
const FIRST: u32 = 1;
const LAST: u32 = 0x7FFF;

/// Commandes rendues a l'interface, qui a sa propre selection a jour.
const FOR_UI: [&str; 6] = ["rename", "cut", "copy", "paste", "delete", "open"];

thread_local! {
    static CURRENT: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        // On clone avant l'appel : l'extension peut rappeler cette fonction.
        let cm = CURRENT.with(|c| c.try_borrow().ok().and_then(|c| c.clone()));
        if let Some(cm) = cm {
            unsafe {
                if let Ok(c3) = cm.cast::<IContextMenu3>() {
                    let mut r = LRESULT(0);
                    if c3.HandleMenuMsg2(m, wp, lp, Some(&mut r)).is_ok() {
                        return r;
                    }
                } else if let Ok(c2) = cm.cast::<IContextMenu2>()
                    && c2.HandleMenuMsg(m, wp, lp).is_ok()
                {
                    return LRESULT(0);
                }
            }
        }
    }
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn owner_window() -> windows::core::Result<HWND> {
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: w!("ExplorerRsMenu"), ..Default::default() };
        RegisterClassW(&wc);
        CreateWindowExW(WS_EX_TOOLWINDOW, w!("ExplorerRsMenu"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None)
    }
}

fn context_menu(paths: &[String]) -> windows::core::Result<IContextMenu> {
    unsafe {
        let mut pidls: Vec<*const ITEMIDLIST> = Vec::new();
        let mut first_err = None;
        for p in paths {
            super::secure::check_exact(p)?;
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            match SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut pidl, 0, None) {
                Ok(()) => pidls.push(pidl),
                Err(e) => first_err = Some(e),
            }
        }
        let r = if pidls.is_empty() {
            Err(first_err.unwrap_or_else(|| E_INVALIDARG.into()))
        } else {
            SHCreateShellItemArrayFromIDLists(&pidls).and_then(|a| a.BindToHandler(None, &BHID_SFUIObject))
        };
        for p in pidls {
            windows::Win32::System::Com::CoTaskMemFree(Some(p as *const _));
        }
        r
    }
}

fn background_menu(dir: &str, hwnd: HWND) -> windows::core::Result<IContextMenu> {
    unsafe {
        let it: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dir), None)?;
        let f: IShellFolder = it.BindToHandler(None, &BHID_SFObject)?;
        f.CreateViewObject(hwnd)
    }
}

pub fn invoke(cm: &IContextMenu, verb: &str) -> windows::core::Result<()> {
    unsafe {
        let menu = CreatePopupMenu()?;
        // Beaucoup de gestionnaires n'acceptent une commande qu'apres ceci.
        let _ = cm.QueryContextMenu(menu, 0, FIRST, LAST, CMF_NORMAL | CMF_EXTENDEDVERBS);
        let a = std::ffi::CString::new(verb).unwrap_or_default();
        let wide = HSTRING::from(verb);
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: CMIC_UNICODE,
            lpVerb: PCSTR(a.as_ptr() as *const u8),
            lpVerbW: PCWSTR(wide.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let r = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
        let _ = DestroyMenu(menu);
        r
    }
}

pub fn invoke_verb(paths: &[String], verb: &str) -> windows::core::Result<()> {
    invoke(&context_menu(paths)?, verb)
}

/// Affiche le menu ; renvoie la commande a confier a l'interface, s'il y en a une.
pub fn show(dir: &str, paths: &[String], x: i32, y: i32, extended: bool) -> windows::core::Result<Option<String>> {
    unsafe {
        let hwnd = owner_window()?;
        let cm = if paths.is_empty() { background_menu(dir, hwnd)? } else { context_menu(paths)? };
        let menu = CreatePopupMenu()?;
        let mut flags = CMF_NORMAL | CMF_EXPLORE;
        if !paths.is_empty() {
            flags |= CMF_CANRENAME;
        }
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        cm.QueryContextMenu(menu, 0, FIRST, LAST, flags).ok()?;
        CURRENT.with(|c| *c.borrow_mut() = Some(cm.clone()));
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, hwnd, None).0 as u32;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        CURRENT.with(|c| *c.borrow_mut() = None);
        let mut verb = None;
        if id >= FIRST {
            let cmd = (id - FIRST) as usize;
            let mut buf = [0u16; 128];
            const GCS_VERBW: u32 = 4;
            if cm.GetCommandString(cmd, GCS_VERBW, None, PSTR(buf.as_mut_ptr() as *mut u8), 127).is_ok() {
                let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
                let v = String::from_utf16_lossy(&buf[..n]).to_lowercase();
                if FOR_UI.contains(&v.as_str()) {
                    verb = Some(v);
                }
            }
            if verb.is_none() {
                let d = HSTRING::from(dir);
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_UNICODE | CMIC_MASK_PTINVOKE,
                    hwnd,
                    // MAKEINTRESOURCE : l'index tient dans le mot bas du pointeur.
                    lpVerb: PCSTR(cmd as *const u8),
                    lpVerbW: PCWSTR(cmd as *const u16),
                    lpDirectoryW: PCWSTR(d.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: POINT { x, y },
                    ..Default::default()
                };
                let r = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
                let _ = DestroyMenu(menu);
                r?;
                return Ok(None);
            }
        }
        let _ = DestroyMenu(menu);
        Ok(verb)
    }
}

/// Laisse vivre les fenetres ouvertes par une commande (Proprietes, partage)
/// puis rend la main une fois tout ferme.
pub fn pump_until_idle(pending: &i32) {
    unsafe extern "system" fn visible(h: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() {
                *(lp.0 as *mut bool) = true;
                return FALSE;
            }
        }
        TRUE
    }
    let refs = unsafe { AtomicI32::from_ptr(pending as *const i32 as *mut i32) };
    let mut idle_since = Instant::now();
    loop {
        unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            let mut any = false;
            let _ = EnumWindows(Some(visible), LPARAM(&mut any as *mut bool as isize));
            if any || refs.load(Ordering::Relaxed) > 0 {
                idle_since = Instant::now();
            }
            if idle_since.elapsed() > Duration::from_millis(2500) {
                return;
            }
            MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
        }
    }
}

/// Libelles du menu classique d'un element, pour les tests.
pub fn labels(path: &str) -> windows::core::Result<Vec<String>> {
    unsafe {
        let cm = context_menu(&[path.into()])?;
        let menu = CreatePopupMenu()?;
        cm.QueryContextMenu(menu, 0, FIRST, LAST, CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME).ok()?;
        let mut v = vec![];
        for i in 0..GetMenuItemCount(Some(menu)) {
            let mut b = [0u16; 200];
            let n = GetMenuStringW(menu, i as u32, Some(&mut b), MF_BYPOSITION);
            v.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        let _ = DestroyMenu(menu);
        Ok(v)
    }
}
