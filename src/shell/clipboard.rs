//! Fichiers dans le presse-papiers (format CF_HDROP, compatible Explorateur).
use std::path::PathBuf;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Shell::*;
use windows::core::w;

struct Open;
impl Open {
    fn new(owner: Option<HWND>) -> Option<Self> {
        // Une autre application peut le tenir un court instant.
        for _ in 0..10 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn global(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len().max(1))?;
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(h));
            return Err(windows::core::Error::from_thread());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}

/// Bloc DROPFILES : en-tete, puis chemins UTF-16 termines par un double zero.
pub fn hdrop(paths: &[PathBuf]) -> windows::core::Result<HGLOBAL> {
    use std::os::windows::ffi::OsStrExt;
    let hdr = size_of::<DROPFILES>();
    let mut b = vec![0u8; hdr];
    b[..4].copy_from_slice(&(hdr as u32).to_le_bytes()); // pFiles
    b[hdr - 4..hdr].copy_from_slice(&1u32.to_le_bytes()); // fWide
    for p in paths {
        for u in p.as_os_str().encode_wide().chain([0]) {
            b.extend_from_slice(&u.to_le_bytes());
        }
    }
    b.extend_from_slice(&[0, 0]);
    global(&b)
}

pub fn has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}

/// Change a chaque ecriture : dit si nos fichiers « coupes » le sont encore.
pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn set_files(owner: isize, paths: &[PathBuf], cut: bool) -> bool {
    let Some(_g) = Open::new(Some(HWND(owner as *mut _))) else { return false };
    unsafe {
        if EmptyClipboard().is_err() {
            return false;
        }
        let Ok(h) = hdrop(paths) else { return false };
        if SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(h.0))).is_err() {
            let _ = GlobalFree(Some(h));
            return false;
        }
        let effect: u32 = if cut { 2 } else { 5 };
        if let Ok(h) = global(&effect.to_le_bytes())
            && SetClipboardData(RegisterClipboardFormatW(w!("Preferred DropEffect")), Some(HANDLE(h.0))).is_err()
        {
            let _ = GlobalFree(Some(h));
        }
    }
    true
}

pub fn clear() {
    if let Some(_g) = Open::new(None) {
        unsafe {
            let _ = EmptyClipboard();
        }
    }
}

/// (fichiers, « couper » ?)
pub fn get_files() -> Option<(Vec<String>, bool)> {
    let _g = Open::new(None)?;
    unsafe {
        let h = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        let mut v = Vec::with_capacity(n as usize);
        for i in 0..n {
            let len = DragQueryFileW(h, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            DragQueryFileW(h, i, Some(&mut buf));
            v.push(String::from_utf16_lossy(&buf[..len]));
        }
        let mut cut = false;
        if let Ok(h) = GetClipboardData(RegisterClipboardFormatW(w!("Preferred DropEffect"))) {
            let g = HGLOBAL(h.0);
            if GlobalSize(g) >= 4 {
                let p = GlobalLock(g) as *const u32;
                if !p.is_null() {
                    cut = p.read_unaligned() & 2 != 0;
                    let _ = GlobalUnlock(g);
                }
            }
        }
        (!v.is_empty()).then_some((v, cut))
    }
}
