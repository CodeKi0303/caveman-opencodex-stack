//! A retained Windows UI, implemented in Rust. Only local commands are routed
//! here. The web dashboard has its own process and remains in dashboard.rs.
use super::*;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, SetScrollInfo},
        Input::KeyboardAndMouse::{
            GetCapture, GetFocus, GetKeyState, VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT,
            VK_SPACE, VK_TAB,
        },
    },
};
mod actions;
mod pages;
mod paint;
mod pod_pages;
mod server;
#[cfg(test)]
pub(super) mod tests;
mod widgets;
mod windows;
use widgets::*;
pub(super) const EVENT: u32 = WM_APP + 96;
pub(super) const RENDER: u32 = WM_APP + 97;
pub(super) const RESIZE: u32 = WM_APP + 98;
const BASE: i32 = 10000;
const BODY: i32 = 8001;
const RAIL: i32 = 8002;
const BODY_GUTTER: i32 = 20;
pub(super) use actions::{back, clicked, edited, finished, pump};
pub(super) use windows::{
    dispatch, draw, field, keyboard_focus, paint_host, resize, resized, shutdown, start,
};
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Screen {
    #[default]
    Main,
    File,
    Server,
    Settings,
    Menu,
    Tools,
    Probe,
    Add,
    Wsl,
    Ssh,
    Recover,
    Models,
    Sync(usize),
    Versions,
    Login,
    DeviceLogin,
    PodTest,
    Details,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tap {
    Run(i32),
    Open(i32, Screen),
    View(Screen),
    Back,
    Fold(u32),
    ListPage { devices: bool, start: usize },
    Toggle(i32),
    Device(String),
    Add,
    Wsl,
    Linux,
    Profile(usize, i32),
    SelectPod(usize),
    Web,
    LocalApps,
    Own,
    Cancel,
    None,
}
#[derive(Default, Clone)]
struct State {
    page: i32,
    screen: Screen,
    pc: String,
    expanded: u64,
    owner: bool,
    web: bool,
    manual_address: bool,
    model_start: usize,
    device_start: usize,
    details_from: Screen,
    result: bool,
    last_live: Option<(String, String)>,
    identity: Option<[u8; 32]>,
    last_pc: String,
    started: Option<(i32, i32, Screen)>,
}
impl State {
    fn expanded(&self, id: u32) -> bool {
        self.expanded & (1 << id) != 0
    }
    fn enter(&mut self, screen: Screen) {
        if screen != self.screen {
            self.expanded = 0;
            self.owner = false;
            self.screen = screen;
        }
    }
}
#[derive(Clone, Copy)]
struct Host {
    root: HWND,
    backing: HWND,
    body: HWND,
    rail: HWND,
    fonts: paint::Fonts,
    logo: HICON,
}
thread_local! {
    static HOST:Cell<Option<Host>>=const{Cell::new(None)};
    static UI:RefCell<State>=RefCell::new(State::default());
    static TREE:RefCell<Rc<Tree>>=RefCell::new(Rc::new(Tree::default()));
    static POOL:RefCell<Vec<HWND>>=const{RefCell::new(Vec::new())};
    static PENDING:RefCell<Option<Tap>>=const{RefCell::new(None)};
    static PROCESSING:Cell<bool>=const{Cell::new(false)};
    static LAYOUT:Cell<bool>=const{Cell::new(false)};
    static SIZING:Cell<bool>=const{Cell::new(false)};
    static DIRTY:Cell<bool>=const{Cell::new(false)};
    static OFFSET:Cell<i32>=const{Cell::new(0)};
    static RAIL_OFFSET:Cell<i32>=const{Cell::new(0)};
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Area {
    Window,
    Rail,
    #[default]
    Body,
}
impl Area {
    fn handle(self, host: Host) -> HWND {
        match self {
            Self::Window => host.root,
            Self::Rail => host.rail,
            Self::Body => host.body,
        }
    }
    fn offset(self) -> i32 {
        match self {
            Self::Window => 0,
            Self::Rail => RAIL_OFFSET.get(),
            Self::Body => OFFSET.get(),
        }
    }
    fn scroll(self, pos: i32) {
        match self {
            Self::Window => {}
            Self::Body => OFFSET.set(pos),
            Self::Rail => RAIL_OFFSET.set(pos),
        }
    }
}

fn current() -> Rc<Tree> {
    TREE.with_borrow(|x| x.clone())
}
fn page() -> i32 {
    PAGE.load(Ordering::Relaxed)
}
fn busy() -> bool {
    BUSY.load(Ordering::Acquire)
}
fn ready(h: HWND, id: i32) -> bool {
    if id == ISSUE_PAGE {
        return true;
    }
    let id = match id {
        QUICK_FIRST => PREP_INSTALL,
        QUICK_NEW => 212,
        QUICK_EXISTING => TO_NETWORK,
        HUB_CHECK => 216, // Same active Pod and certificate binding as Update.
        PC_JOIN => PC_STATUS,
        PC_FORCE => PC_SYNC,
        MODEL_FORCE => DASHBOARD_SYNC,
        CA_PICK | CA_CLEAR | CA_APPLY | CA_ONLY | CA_REMOVE => OUT_RETRY,
        _ => id,
    };
    let hwnd = item(h, id);
    !hwnd.is_null() && unsafe { IsWindowEnabled(hwnd) != 0 }
}
pub(super) fn active() -> bool {
    HOST.get().is_some()
}
pub(super) fn input_pending() -> bool {
    if !active() {
        return false;
    }
    if PROCESSING.get() || LAYOUT.get() || PENDING.with_borrow(Option::is_some) {
        return true;
    }
    unsafe {
        if !GetCapture().is_null()
            || GetKeyState(VK_SPACE as i32) < 0
            || GetKeyState(VK_RETURN as i32) < 0
        {
            return true;
        }
        let focus = GetFocus();
        if !focus.is_null() {
            for id in [DEST, PC_TARGET, CHOOSE_MODEL, PROFILES] {
                let combo = item(HOST.get().unwrap().root, id);
                if (focus == combo || IsChild(combo, focus) != 0)
                    && SendMessageW(combo, CB_GETDROPPEDSTATE, 0, 0) != 0
                {
                    return true;
                }
            }
        }
    }
    false
}
pub(super) fn push(h: HWND, force: bool) {
    let Some(host) = HOST.get().filter(|x| x.root == h) else {
        return;
    };
    if LAYOUT.get() || PROCESSING.get() {
        DIRTY.set(true);
        return;
    }
    if !force && input_pending() {
        DIRTY.set(true);
        return;
    }
    let old = current();
    let view = desktop::current();
    let identity = view.account.as_ref().map(|p| p.key_id);
    let ui = UI.with_borrow_mut(|s| {
        if s.identity != identity {
            s.identity = identity;
            s.last_live = None;
            if s.page == CLIENTS
                && !view
                    .account
                    .as_ref()
                    .is_some_and(|a| a.recent.contains(&s.pc))
            {
                s.pc.clear()
            }
        }
        if s.page != page() {
            s.page = page();
            s.model_start = 0;
            s.device_start = 0;
            s.owner = false;
            s.expanded = 0;
            if s.page != CLIENTS {
                s.pc.clear()
            }
        }
        s.clone()
    });
    let tree = pages::compose(host, &ui, &view);
    DIRTY.set(false);
    if !force && *old == tree {
        return;
    }
    let reset = old.key != tree.key;
    if reset {
        OFFSET.set(0)
    }
    let new = Rc::new(tree);
    TREE.with_borrow_mut(|slot| *slot = new.clone());
    windows::arrange(host, &old, &new, reset);
}
thread_local! {
    static CLI:RefCell<(Option<String>,Option<bool>)>=const{RefCell::new((None,None))};
}
pub(super) fn cli_changed() -> bool {
    let stamp = (win_cli::current_version(), win_cli::signed());
    CLI.with_borrow_mut(|v| {
        if *v == stamp {
            return false;
        }
        *v = stamp;
        true
    })
}
pub(super) fn force_after_input(h: HWND) {
    if active() && DIRTY.get() && !input_pending() {
        push(h, true);
    }
}
fn combo(h: HWND, id: i32) -> Vec<String> {
    let ctl = item(h, id);
    let n = unsafe { SendMessageW(ctl, CB_GETCOUNT, 0, 0) }.clamp(0, 512);
    (0..n as usize)
        .filter_map(|i| unsafe {
            let len = SendMessageW(ctl, CB_GETLBTEXTLEN, i, 0);
            if !(1..=512).contains(&len) {
                return None;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let read = SendMessageW(ctl, CB_GETLBTEXT, i, buf.as_mut_ptr() as isize);
            (read == len).then(|| String::from_utf16_lossy(&buf[..len as usize]))
        })
        .collect()
}
