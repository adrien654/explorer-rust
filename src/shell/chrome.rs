//! Barre de titre dessinee par l'interface, tout en gardant une vraie fenetre
//! Windows : ombre, coins arrondis, ancrage et menu Snap du bouton Agrandir.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub type Rect = [i32; 4]; // gauche, haut, droite, bas (pixels, zone client)

#[derive(Default)]
struct Zones {
    caption_h: i32,
    solid: Vec<Rect>,
    max: Rect,
}

static ZONES: Mutex<Zones> = Mutex::new(Zones { caption_h: 0, solid: Vec::new(), max: [0; 4] });
pub static HWND_MAIN: AtomicIsize = AtomicIsize::new(0);
pub static MAX_HOVER: AtomicBool = AtomicBool::new(false);
pub static MAX_DOWN: AtomicBool = AtomicBool::new(false);
static CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

/// Raccourcis que egui transforme avant de nous les montrer (Ctrl+V sans
/// texte est perdu, Maj+Suppr devient « couper ») : on les lit a la source.
pub static KEYS: AtomicU32 = AtomicU32::new(0);
pub const K_COPY: u32 = 1;
pub const K_CUT: u32 = 2;
pub const K_PASTE: u32 = 4;
pub const K_DELETE: u32 = 8;
pub const K_SHIFT_DELETE: u32 = 16;

/// `caption_h` : hauteur deplacable ; `solid` : zones cliquables a l'interieur.
pub fn set_zones(caption_h: i32, solid: Vec<Rect>, max: Rect) {
    if let Ok(mut z) = ZONES.lock() {
        *z = Zones { caption_h, solid, max };
    }
}

fn inside(r: &Rect, p: POINT) -> bool {
    p.x >= r[0] && p.x < r[2] && p.y >= r[1] && p.y < r[3]
}

fn wake() {
    if let Ok(c) = CTX.lock()
        && let Some(c) = c.as_ref()
    {
        c.request_repaint();
    }
}

pub fn install(hwnd: isize, ctx: &eframe::egui::Context) {
    HWND_MAIN.store(hwnd, Relaxed);
    if let Ok(mut c) = CTX.lock() {
        *c = Some(ctx.clone());
    }
    let h = HWND(hwnd as *mut _);
    unsafe {
        let (mut client, mut outer) = (RECT::default(), RECT::default());
        let _ = GetClientRect(h, &mut client);
        let _ = GetWindowRect(h, &mut outer);
        if !SetWindowSubclass(h, Some(proc), 1, 0).as_bool() {
            return;
        }
        // La zone client absorbe la barre de titre : on retire cette hauteur
        // a la fenetre pour que la surface de dessin garde sa taille.
        let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        if IsZoomed(h).as_bool() {
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, flags | SWP_NOSIZE);
        } else {
            let bottom = GetSystemMetricsForDpi(SM_CYSIZEFRAME, GetDpiForWindow(h)) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, GetDpiForWindow(h));
            let _ = SetWindowPos(h, None, 0, 0, outer.right - outer.left, client.bottom + bottom, flags);
        }
        // Et on annonce la taille reelle, meme si Windows la juge inchangee.
        let _ = GetClientRect(h, &mut client);
        let state = if IsZoomed(h).as_bool() { SIZE_MAXIMIZED } else { SIZE_RESTORED };
        let _ = PostMessageW(Some(h), WM_SIZE, WPARAM(state as usize), LPARAM((client.bottom << 16 | client.right & 0xFFFF) as isize));
    }
}

pub fn set_dark(dark: bool) {
    let h = HWND(HWND_MAIN.load(Relaxed) as *mut _);
    let v = windows::core::BOOL::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as *const _, 4);
    }
}

pub fn toggle_maximize() {
    let h = HWND(HWND_MAIN.load(Relaxed) as *mut _);
    unsafe {
        let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
    }
}

pub fn is_maximized() -> bool {
    unsafe { IsZoomed(HWND(HWND_MAIN.load(Relaxed) as *mut _)).as_bool() }
}

fn hover(on: bool) {
    if MAX_HOVER.swap(on, Relaxed) != on {
        wake();
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    // Une panique ne doit jamais traverser une fonction de rappel Windows.
    match std::panic::catch_unwind(|| unsafe { handle(h, m, wp, lp) }) {
        Ok(Some(r)) => r,
        _ => unsafe { DefSubclassProc(h, m, wp, lp) },
    }
}

unsafe fn handle(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    unsafe {
        match m {
            WM_NCCALCSIZE if wp.0 != 0 => {
                let p = lp.0 as *mut NCCALCSIZE_PARAMS;
                if p.is_null() {
                    return None;
                }
                let top = (*p).rgrc[0].top;
                let r = DefSubclassProc(h, m, wp, lp);
                (*p).rgrc[0].top = top + if IsZoomed(h).as_bool() { frame(h) } else { 0 };
                Some(r)
            }
            WM_NCHITTEST => {
                let r = DefSubclassProc(h, m, wp, lp);
                if r.0 as u32 != HTCLIENT {
                    return Some(r);
                }
                let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
                let _ = ScreenToClient(h, &mut p);
                let z = ZONES.lock().ok()?;
                let edge = GetDpiForWindow(h) as i32 * 4 / 96;
                let ht = if p.y < edge && !IsZoomed(h).as_bool() {
                    HTTOP
                } else if inside(&z.max, p) {
                    HTMAXBUTTON
                } else if p.y < z.caption_h && !z.solid.iter().any(|r| inside(r, p)) {
                    HTCAPTION
                } else {
                    HTCLIENT
                };
                Some(LRESULT(ht as isize))
            }
            WM_NCMOUSEMOVE => {
                hover(wp.0 as u32 == HTMAXBUTTON);
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                None
            }
            WM_NCMOUSELEAVE | WM_MOUSELEAVE | WM_MOUSEMOVE => {
                hover(false);
                if m == WM_NCMOUSELEAVE {
                    MAX_DOWN.store(false, Relaxed);
                }
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => {
                MAX_DOWN.store(true, Relaxed);
                wake();
                Some(LRESULT(0))
            }
            WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => {
                if MAX_DOWN.swap(false, Relaxed) {
                    toggle_maximize();
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let alt = GetKeyState(VK_MENU.0 as i32) < 0;
                // Repetition ignoree : garder Ctrl+V enfonce ne colle qu'une fois.
                let repeat = lp.0 >> 30 & 1 == 1;
                let k = match wp.0 as u16 {
                    0x43 if ctrl && !shift && !alt => K_COPY,
                    0x58 if ctrl && !shift && !alt => K_CUT,
                    0x56 if ctrl && !shift && !alt => K_PASTE,
                    0x2E if shift && !ctrl => K_SHIFT_DELETE,
                    0x2E if !ctrl => K_DELETE,
                    _ => 0,
                };
                if k != 0 && !repeat {
                    KEYS.fetch_or(k, Relaxed);
                    wake();
                }
                None
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(h, Some(proc), 1);
                None
            }
            _ => None,
        }
    }
}

unsafe fn frame(h: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(h);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}
