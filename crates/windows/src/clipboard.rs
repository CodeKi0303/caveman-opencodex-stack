//! One explicitly approved clipboard transfer for browser HTTP Basic login.
//! Keep this out of Windows cloud sync and clipboard history, and only clear
//! the clipboard when its contents are still ours.
use crate::native::{t, wide};
use anyhow::{Result, ensure};
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};
use zeroize::{Zeroize, Zeroizing};
pub const TIMER: usize = 3;
static SEQUENCE: AtomicU32 = AtomicU32::new(0);

struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

fn open(h: HWND) -> Result<Clipboard> {
    ensure!(
        unsafe { OpenClipboard(h) } != 0,
        "{}",
        t("클립보드를 열 수 없습니다.", "Clipboard unavailable.")
    );
    Ok(Clipboard)
}

fn publish(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let allocation = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        ensure!(!allocation.is_null(), "Clipboard allocation failed");
        let buffer = GlobalLock(allocation).cast::<u8>();
        if buffer.is_null() {
            GlobalFree(allocation);
            anyhow::bail!("Clipboard lock failed");
        }
        buffer.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        GlobalUnlock(allocation);
        if SetClipboardData(format, allocation).is_null() {
            let buffer = GlobalLock(allocation).cast::<u8>();
            if !buffer.is_null() {
                std::slice::from_raw_parts_mut(buffer, bytes.len()).zeroize();
                GlobalUnlock(allocation);
            }
            GlobalFree(allocation);
            anyhow::bail!("Clipboard write failed");
        }
    }
    Ok(())
}

pub fn copy(h: HWND, key: &str) -> Result<()> {
    let clipboard = open(h)?;
    ensure!(unsafe { EmptyClipboard() } != 0, "Clipboard unavailable");
    for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        let format = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        ensure!(format != 0, "Clipboard privacy flags unavailable");
        publish(format, &0u32.to_ne_bytes())?;
    }
    let secret = Zeroizing::new(wide(key));
    let bytes =
        unsafe { std::slice::from_raw_parts(secret.as_ptr().cast::<u8>(), secret.len() * 2) };
    publish(CF_UNICODETEXT as u32, bytes)?;
    SEQUENCE.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Relaxed);
    drop(clipboard);
    if unsafe { SetTimer(h, TIMER, 30_000, None) } == 0 {
        clear(h);
        anyhow::bail!("Clipboard timer unavailable");
    }
    Ok(())
}

pub fn clear(h: HWND) {
    let expected = SEQUENCE.load(Ordering::Relaxed);
    if expected == 0 {
        return;
    }
    if let Ok(_clipboard) = open(h) {
        unsafe {
            if GetClipboardSequenceNumber() == expected && EmptyClipboard() == 0 {
                return;
            }
            SEQUENCE.store(0, Ordering::Relaxed);
            KillTimer(h, TIMER);
        }
    }
}
