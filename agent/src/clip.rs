//! Text on the clipboard.
use crate::shared::{Res, fail};
use windows::Win32::{
    Foundation::{HANDLE, HGLOBAL},
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
};

struct Open;
impl Open {
    /// Another program may hold it for a moment.
    fn new() -> Res<Self> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        fail("failed", "Another program holds the clipboard.")
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn get() -> Res<String> {
    let _o = Open::new()?;
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0.into()).is_err() {
            return Ok(String::new());
        }
        let h = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0.into())?.0);
        let p = GlobalLock(h).cast::<u16>();
        if p.is_null() {
            return fail("failed", "The clipboard could not be read.");
        }
        let all = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
        let end = all.iter().position(|c| *c == 0).unwrap_or(all.len()).min(500_000);
        let s = String::from_utf16_lossy(&all[..end]);
        let _ = GlobalUnlock(h);
        Ok(s.replace("\r\n", "\n"))
    }
}
pub fn set(text: &str) -> Res {
    let t: Vec<u16> = text.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    let _o = Open::new()?;
    unsafe {
        EmptyClipboard()?;
        let h = GlobalAlloc(GMEM_MOVEABLE, t.len() * 2)?;
        let p = GlobalLock(h).cast::<u16>();
        if p.is_null() {
            return fail("failed", "There is no memory for the clipboard.");
        }
        std::ptr::copy_nonoverlapping(t.as_ptr(), p, t.len());
        let _ = GlobalUnlock(h);
        // From here on the memory belongs to Windows.
        SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(h.0)))?;
    }
    Ok(())
}
