//! The window owns only a credential-free view. Reading credentials, waiting
//! for a tray response and parsing the model catalog belong off the UI thread.
use super::*;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
pub(super) const CHANGED: u32 = WM_APP + 109;
pub(super) const TIMER: usize = 1;

#[derive(Clone, PartialEq)]
pub(super) struct Account {
    pub name: String,
    pub port: u16,
    pub url: String,
    pub mode: String,
    pub web: Option<u16>,
    pub compression: bool,
    pub recent: Vec<String>,
    pub key_id: [u8; 32],
    pub(super) public: Value,
}
#[derive(Clone, PartialEq)]
pub(super) struct View {
    pub state: Status,
    pub applied: bool,
    pub claude: bool,
    pub account: Option<Account>,
    pub saved: Vec<String>,
}
impl View {
    pub fn read() -> Self {
        let state = status();
        let applied = client::is_applied().unwrap_or(false);
        let claude = applied && !client::managed_codex_only().unwrap_or(true);
        let account = client::load().ok().map(|p| {
            let selected = client::diagnostic_model();
            let metadata = if applied {
                selected
                    .as_deref()
                    .and_then(|slug| client::cached_model_summary(&p, slug))
            } else {
                None
            };
            let recent = client::remote_pc::recent(&p).unwrap_or_default();
            let web = p.admin_port.filter(|port| {
                p.admin_key.is_some() && admin::browser_url(&p.url, *port).is_some()
            });
            let public = json!({"name":p.name,"url":p.url,"port":p.port,"mode":p.mode,
                "web":web,"compression":p.compression,"applied":applied,"claude":claude,
                "model":selected,"metadata":metadata,"recent":recent,
                "online":matches!(state,Status::Ready|Status::Online),"remote":pc::reports(&p)});
            let key_id = models::identify(&p);
            Account {
                name: p.name,
                port: p.port,
                url: p.url,
                mode: p.mode,
                web,
                compression: p.compression,
                recent,
                key_id,
                public,
            }
        });
        Self {
            state,
            applied,
            claude,
            account,
            saved: client::profiles().unwrap_or_default(),
        }
    }
    pub fn profile(&self) -> Option<&Value> {
        self.account.as_ref().map(|a| &a.public)
    }
}
thread_local! {
    static CURRENT:RefCell<Option<Rc<View>>>=const{RefCell::new(None)};
    static REVISION:Cell<usize>=const{Cell::new(1)};
}
static READING: AtomicBool = AtomicBool::new(false);
static NEXT: Mutex<Option<(usize, View)>> = Mutex::new(None);
pub(super) fn current() -> Rc<View> {
    CURRENT.with_borrow_mut(|v| v.get_or_insert_with(|| Rc::new(View::read())).clone())
}
pub(super) fn replace(view: View) {
    invalidate();
    CURRENT.with_borrow_mut(|v| *v = Some(Rc::new(view)));
}
pub(super) fn invalidate() {
    REVISION.set(REVISION.get().wrapping_add(1));
}
pub(super) fn schedule(h: HWND) {
    if BUSY.load(Ordering::Acquire) || READING.swap(true, Ordering::AcqRel) {
        return;
    }
    let generation = REVISION.get();
    let hwnd = h as usize;
    let spawn = std::thread::Builder::new()
        .name("hub-status".into())
        .spawn(move || {
            let view = View::read();
            *NEXT.lock().unwrap() = Some((generation, view));
            if unsafe { PostMessageW(hwnd as HWND, CHANGED, 0, 0) } == 0 {
                READING.store(false, Ordering::Release);
            }
        });
    if spawn.is_err() {
        READING.store(false, Ordering::Release)
    }
}
pub(super) fn deliver(h: HWND) {
    let item = NEXT.lock().unwrap().take();
    READING.store(false, Ordering::Release);
    let Some((generation, view)) = item else {
        return;
    };
    if generation != REVISION.get() || BUSY.load(Ordering::Acquire) || surface::input_pending() {
        return;
    }
    let previous = current();
    let changed = previous
        .account
        .as_ref()
        .map(|a| (a.key_id, a.port, a.web, a.compression))
        != view
            .account
            .as_ref()
            .map(|a| (a.key_id, a.port, a.web, a.compression))
        || previous.applied != view.applied
        || previous.claude != view.claude
        || previous.saved != view.saved;
    let needs_refresh = *previous != view;
    if needs_refresh {
        replace(view);
        if changed { refresh(h) } else { status_line(h) }
    }
    // Unchanged polls neither rebuild the layout nor touch focused controls.
    if needs_refresh || surface::cli_changed() {
        surface::push(h, changed);
    }
}
