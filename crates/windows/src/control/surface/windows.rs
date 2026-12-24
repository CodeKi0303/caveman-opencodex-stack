//! Native scroll panes, owner-drawn buttons and retained Win32 edit controls.
//! Text input, selection, IME, password masking and combo lists stay native.
use super::*;
use windows_sys::Win32::UI::Controls::{CB_SETCUEBANNER, EM_SETCUEBANNER, EM_SETMARGINS};
const PANE: &str = "CaveCodex.Hub.NativePane.1";
const EDITS: &[i32] = &[
    PATH,
    PASSWORD,
    DEST,
    PC_TARGET,
    PC_VERSION,
    WINDOWS_VERSION,
    PC_MODEL,
    LIVE_MODEL,
    CHOOSE_MODEL,
    POD_NAME,
    BIND,
    GATEWAY_PORT,
    ADMIN_PORT,
    INSTALL_IMAGE,
    HUB_MODEL,
    SHARED_URL,
    PROXY_URL,
    SHARED_KEY,
    SHARED_MODEL,
    IMAGE,
    VERSION,
    DEVICE,
    CALLBACK,
    ISSUE_DEVICE,
    ISSUE_PORT,
    ISSUE_LINK,
    ISSUE_PATH,
    ISSUE_PASS,
    DELETE_NAME,
    OUTPUT,
];

pub(in crate::control) fn field(parent: HWND, id: i32) -> HWND {
    let top = unsafe { GetDlgItem(parent, id) };
    if !top.is_null() {
        return top;
    }
    HOST.get()
        .filter(|host| host.root == parent)
        .map(|host| unsafe {
            let input = GetDlgItem(host.body, id);
            if input.is_null() {
                GetDlgItem(host.backing, id)
            } else {
                input
            }
        })
        .unwrap_or(null_mut())
}
fn area(win: HWND) -> Area {
    match HOST.get() {
        Some(host) if host.rail == win => Area::Rail,
        Some(host) if host.body == win => Area::Body,
        _ => Area::Window,
    }
}
unsafe extern "system" fn pane_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                paint::canvas(hwnd, area(hwnd));
                0
            }
            WM_ERASEBKGND => 1,
            WM_COMMAND
                if matches!(
                    (w >> 16) as u32,
                    EN_SETFOCUS | EN_KILLFOCUS | CBN_SETFOCUS | CBN_KILLFOCUS
                ) =>
            {
                InvalidateRect(hwnd, null(), 0);
                SendMessageW(GetParent(hwnd), message, w, l)
            }
            WM_COMMAND | WM_DRAWITEM | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC
            | WM_CTLCOLOREDIT | WM_CTLCOLORSCROLLBAR => {
                SendMessageW(GetParent(hwnd), message, w, l)
            }
            WM_VSCROLL => {
                scroll_bar(hwnd, (w & 0xffff) as i32);
                0
            }
            WM_MOUSEWHEEL => {
                wheel(area(hwnd), w);
                0
            }
            _ => DefWindowProcW(hwnd, message, w, l),
        }
    }
}
fn pane(root: HWND, id: i32) -> HWND {
    unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            wide(PANE).as_ptr(),
            null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VSCROLL,
            0,
            0,
            1,
            1,
            root,
            id as _,
            GetModuleHandleW(null()),
            null(),
        )
    }
}
pub(in crate::control) fn start(h: HWND) -> Result<()> {
    unsafe {
        let module = GetModuleHandleW(null());
        let class = wide(PANE);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(pane_proc),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        ensure!(
            RegisterClassW(&wc) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
            "Native pane class unavailable"
        );
        // The legacy command handlers still use native controls as a backing
        // store. Keep those off-screen controls out of the visible window's
        // layout, focus order and accessibility tree.
        let backing = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            module,
            null(),
        );
        let rail = pane(h, RAIL);
        let body = pane(h, BODY);
        if rail.is_null() || body.is_null() || backing.is_null() {
            if !backing.is_null() {
                DestroyWindow(backing);
            }
            if !rail.is_null() {
                DestroyWindow(rail);
            }
            if !body.is_null() {
                DestroyWindow(body);
            }
            anyhow::bail!("Cannot create native view");
        }
        let logo = LoadImageW(
            module,
            101usize as *const u16,
            IMAGE_ICON,
            scale(32),
            scale(32),
            LR_SHARED,
        );
        let host = Host {
            root: h,
            backing,
            rail,
            body,
            fonts: paint::Fonts::new(),
            logo,
        };
        HOST.set(Some(host));
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            let next = GetWindow(child, GW_HWNDNEXT);
            if child != rail && child != body {
                ShowWindow(child, SW_HIDE);
                let id = GetDlgCtrlID(child);
                if !EDITS.contains(&id) {
                    SetParent(child, backing);
                } else {
                    SetParent(child, body);
                    SendMessageW(child, WM_SETFONT, host.fonts.get(Face::Body) as usize, 0);
                    if !matches!(id, PC_TARGET | DEST | CHOOSE_MODEL | OUTPUT) {
                        let style = GetWindowLongW(child, GWL_EXSTYLE) as u32;
                        SetWindowLongW(child, GWL_EXSTYLE, (style & !WS_EX_CLIENTEDGE) as i32);
                        SendMessageW(child, EM_SETMARGINS, 3, 2 | (2 << 16));
                    }
                }
            }
            child = next;
        }
        let style = GetWindowLongW(h, GWL_STYLE) as u32;
        SetWindowLongW(
            h,
            GWL_STYLE,
            (style | WS_THICKFRAME | WS_MAXIMIZEBOX) as i32,
        );
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    UI.with_borrow_mut(|s| {
        *s = State {
            page: page(),
            web: true,
            ..Default::default()
        }
    });
    actions::prepare_page(h, page());
    push(h, true);
    Ok(())
}
pub(in crate::control) fn shutdown() {
    if let Some(host) = HOST.take() {
        unsafe {
            DestroyWindow(host.backing);
        }
        host.fonts.release()
    }
    TREE.with_borrow_mut(|t| *t = Rc::new(Tree::default()));
    POOL.with_borrow_mut(Vec::clear);
    PENDING.with_borrow_mut(|s| {
        s.take();
    });
    SIZING.set(false);
    PROCESSING.set(false);
    LAYOUT.set(false);
    DIRTY.set(false);
    OFFSET.set(0);
    RAIL_OFFSET.set(0);
}
pub(in crate::control) fn resize(h: HWND) {
    if active() && !SIZING.replace(true) {
        unsafe {
            PostMessageW(h, RESIZE, 0, 0);
        }
    }
}
pub(in crate::control) fn resized(h: HWND) {
    SIZING.set(false);
    if active() && unsafe { IsIconic(h) } == 0 {
        push(h, true);
    }
}
pub(in crate::control) fn paint_host(h: HWND) {
    paint::canvas(h, Area::Window)
}
pub(in crate::control) fn draw(draw: &DRAWITEMSTRUCT) {
    paint::button(draw)
}
fn place(hwnd: HWND, b: Box2, top: i32, dropdown: bool, flags: u32) {
    let r = b.win(top);
    let ht = if dropdown {
        scale(255)
    } else {
        r.bottom - r.top
    };
    unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            r.left,
            r.top,
            r.right - r.left,
            ht,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | flags,
        );
    }
}
fn origin(a: Area, pos: i32, tree: &Tree) -> i32 {
    let pos = pos.clamp(0, tree.limit(a));
    a.scroll(pos);
    pos
}
fn mark_scrollbar(hwnd: HWND, a: Area, tree: &Tree) {
    let height = if a == Area::Body {
        tree.main.h
    } else {
        tree.rail.h
    };
    let info = SCROLLINFO {
        cbSize: size_of::<SCROLLINFO>() as u32,
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
        nMax: tree.limit(a) + height - 1,
        nPage: height as u32,
        nPos: origin(a, a.offset(), tree),
        ..Default::default()
    };
    unsafe {
        SetScrollInfo(hwnd, SB_VERT, &info, 1);
    }
}
fn new_button(container: HWND, i: usize, fonts: paint::Fonts) -> HWND {
    unsafe {
        let win = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32 | BS_NOTIFY as u32,
            0,
            0,
            1,
            1,
            container,
            (BASE as usize + i) as _,
            GetModuleHandleW(null()),
            null(),
        );
        if !win.is_null() {
            SendMessageW(win, WM_SETFONT, fonts.get(Face::Strong) as usize, 0);
        }
        win
    }
}
fn entry_pos(input: &Entry) -> Box2 {
    let b = input.pos;
    if input.id == OUTPUT {
        return b;
    }
    if input.combo {
        return rect(b.x + 5, b.y + 5, b.w - 10, b.h - 10);
    }
    rect(b.x + 10, b.y + 8, b.w - 20, 23)
}
pub(super) fn arrange(host: Host, old: &Tree, tree: &Tree, reset: bool) {
    if LAYOUT.replace(true) {
        return;
    }
    let mut pool = POOL.with_borrow_mut(std::mem::take);
    unsafe {
        let focused = GetFocus();
        if reset && !focused.is_null() && IsChild(host.root, focused) != 0 {
            SetFocus(host.root);
        }
        for (idx, &window) in pool.iter().enumerate() {
            if idx >= tree.buttons.len() {
                ShowWindow(window, SW_HIDE);
            }
        }
        for prev in &old.fields {
            if !tree.fields.iter().any(|f| f.id == prev.id) {
                ShowWindow(item(host.root, prev.id), SW_HIDE);
            }
        }
        if tree.rail.w > 0 {
            place(host.rail, tree.rail, 0, false, 0);
            mark_scrollbar(host.rail, Area::Rail, tree);
        } else {
            ShowWindow(host.rail, SW_HIDE);
        }
        place(host.body, tree.main, 0, false, 0);
        mark_scrollbar(host.body, Area::Body, tree);
        for (i, b) in tree.buttons.iter().enumerate() {
            let parent = b.area.handle(host);
            if i == pool.len() {
                pool.push(new_button(parent, i, host.fonts));
            }
            let child = pool[i];
            if child.is_null() {
                continue;
            }
            if GetParent(child) != parent {
                ShowWindow(child, SW_HIDE);
                SetParent(child, parent);
            }
            let old_style = GetWindowLongW(child, GWL_STYLE) as u32;
            let style = if b.tap == Tap::None {
                old_style & !WS_TABSTOP
            } else {
                old_style | WS_TABSTOP
            };
            if style != old_style {
                SetWindowLongW(child, GWL_STYLE, style as i32);
            }
            if old.buttons.get(i) != Some(b) {
                SetWindowTextW(child, wide(b.caption()).as_ptr());
            }
            EnableWindow(child, b.enabled as i32);
            place(child, b.pos, b.area.offset(), false, 0);
            InvalidateRect(child, null(), 0);
        }
        for input in &tree.fields {
            let edit = item(host.root, input.id);
            if edit.is_null() {
                continue;
            }
            if input.id != OUTPUT {
                EnableWindow(edit, i32::from(!tree.busy));
            }
            if input.id == PC_VERSION {
                let hint = if matches!(tree.key.1, Screen::Ssh | Screen::Wsl) {
                    t("기존 또는 동봉 버전", "Installed or bundled version")
                } else {
                    t("빈칸은 최신 안정 버전", "Blank for latest stable")
                };
                SendMessageW(edit, EM_SETCUEBANNER, 1, wide(hint).as_ptr() as isize);
            }
            if input.id == PC_TARGET {
                let hint = if tree.key.1 == Screen::Wsl {
                    t("배포판 선택", "Choose distribution")
                } else {
                    t("user@host 또는 SSH 별칭", "user@host or SSH alias")
                };
                SendMessageW(edit, CB_SETCUEBANNER, 0, wide(hint).as_ptr() as isize);
            }
            if input.id == ADMIN_PORT {
                SendMessageW(
                    edit,
                    EM_SETCUEBANNER,
                    1,
                    wide(t("자동 선택", "Automatic")).as_ptr() as isize,
                );
            }
            place(edit, entry_pos(input), OFFSET.get(), input.combo, 0);
        }
        for win in [host.root, host.body, host.rail] {
            InvalidateRect(win, null(), 0);
        }
    }
    POOL.with_borrow_mut(|v| *v = pool);
    LAYOUT.set(false);
    if reset
        && unsafe { IsWindowVisible(host.root) != 0 && GetForegroundWindow() == host.root }
        && let Some(first) = tree
            .fields
            .iter()
            .find(|f| f.id != OUTPUT && f.pos.y < tree.main.h - 40)
    {
        unsafe {
            SetFocus(item(host.root, first.id));
        }
    }
}
fn scroll_to(a: Area, to: i32) {
    if a == Area::Window {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let tree = current();
    if to.clamp(0, tree.limit(a)) == a.offset() || LAYOUT.replace(true) {
        return;
    }
    let pos = origin(a, to, &tree);
    let win = a.handle(host);
    let windows = POOL.with_borrow(Clone::clone);
    // Moving one HWND can cover the previous position of its next sibling.
    // Never copy those pixels into a button that has yet to move.
    const MOVING: u32 = SWP_NOREDRAW | SWP_NOCOPYBITS;
    unsafe {
        for (i, b) in tree.buttons.iter().enumerate().filter(|(_, b)| b.area == a) {
            if let Some(&hwnd) = windows.get(i)
                && !hwnd.is_null()
            {
                place(hwnd, b.pos, pos, false, MOVING);
                // Request the whole button even when the pane temporarily
                // clips an edge behind its scrollbar.
                InvalidateRect(hwnd, null(), 0);
            }
        }
        if a == Area::Body {
            for entry in &tree.fields {
                place(
                    item(host.root, entry.id),
                    entry_pos(entry),
                    pos,
                    entry.combo,
                    MOVING,
                );
            }
        }
        mark_scrollbar(win, a, &tree);
        // The pane uses WS_CLIPCHILDREN. Include its owner-drawn buttons
        // and native fields in one queued repaint at their final positions.
        RedrawWindow(
            win,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_FRAME | RDW_ERASE,
        );
    }
    LAYOUT.set(false);
}
fn scroll_bar(win: HWND, what: i32) {
    let a = area(win);
    let tree = current();
    let height = if a == Area::Body {
        tree.main.h
    } else {
        tree.rail.h
    };
    let mut si = SCROLLINFO {
        cbSize: size_of::<SCROLLINFO>() as u32,
        fMask: SIF_ALL,
        ..Default::default()
    };
    unsafe {
        GetScrollInfo(win, SB_VERT, &mut si);
    }
    let to = match what {
        SB_LINEUP => si.nPos - 33,
        SB_LINEDOWN => si.nPos + 33,
        SB_PAGEUP => si.nPos - height + 35,
        SB_PAGEDOWN => si.nPos + height - 35,
        SB_TOP => 0,
        SB_BOTTOM => si.nMax,
        SB_THUMBPOSITION | SB_THUMBTRACK => si.nTrackPos,
        _ => return,
    };
    scroll_to(a, to);
}
fn wheel(a: Area, w: usize) {
    let steps = (w >> 16) as i16 as i32;
    let pane = if a == Area::Rail && current().limit(a) > 0 {
        a
    } else {
        Area::Body
    };
    scroll_to(pane, pane.offset() - steps * 64 / 120);
}
fn tab_targets(host: Host, tree: &Tree) -> Vec<(HWND, Area, Box2)> {
    let handles = POOL.with_borrow(Clone::clone);
    let mut entries: Vec<_> = tree
        .buttons
        .iter()
        .zip(handles)
        .filter(|(b, _)| b.enabled && b.tap != Tap::None)
        .map(|(b, h)| (h, b.area, b.pos))
        .collect();
    entries.extend(
        tree.fields
            .iter()
            .map(|f| (item(host.root, f.id), Area::Body, f.pos)),
    );
    entries.retain(|(h, _, _)| unsafe {
        !h.is_null() && IsWindowEnabled(*h) != 0 && IsWindowVisible(*h) != 0
    });
    entries.sort_by_key(|(_, a, r)| {
        (
            match a {
                Area::Window if r.y < 50 => 0,
                Area::Rail => 1,
                Area::Body => 2,
                Area::Window => 3,
            },
            r.y,
            r.x,
        )
    });
    entries
}
fn reveal(a: Area, b: Box2) {
    if a == Area::Window {
        return;
    }
    let tree = current();
    let height = if a == Area::Body {
        tree.main.h
    } else {
        tree.rail.h
    };
    if b.y < a.offset() {
        scroll_to(a, b.y - 10)
    } else if b.end() > a.offset() + height {
        scroll_to(a, b.end() + 10 - height)
    }
}
pub(in crate::control) fn keyboard_focus(id: i32) {
    if LAYOUT.get()
        || unsafe {
            GetKeyState(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON as i32) < 0
        }
    {
        return;
    }
    let tree = current();
    if id >= BASE {
        if let Some(b) = tree.buttons.get((id - BASE) as usize) {
            reveal(b.area, b.pos)
        }
    } else if let Some(f) = tree.fields.iter().find(|f| f.id == id) {
        reveal(Area::Body, f.pos)
    }
}
fn tab(backwards: bool) {
    let Some(host) = HOST.get() else { return };
    let tree = current();
    let items = tab_targets(host, &tree);
    let len = items.len();
    if len == 0 {
        return;
    }
    let focus = unsafe { GetFocus() };
    let index = items
        .iter()
        .position(|(w, _, _)| *w == focus || unsafe { IsChild(*w, focus) != 0 });
    let index = if backwards {
        (index.unwrap_or(0) + len - 1) % len
    } else {
        index.map_or(0, |i| (i + 1) % len)
    };
    let (window, a, b) = items[index];
    reveal(a, b);
    unsafe {
        SetFocus(window);
    }
}
fn dropdown_open(host: Host) -> bool {
    [DEST, PC_TARGET, CHOOSE_MODEL]
        .iter()
        .any(|&id| unsafe { SendMessageW(item(host.root, id), CB_GETDROPPEDSTATE, 0, 0) != 0 })
}
// An IME may use Return, Tab or Escape while composing a Korean syllable.
fn composing(window: HWND) -> bool {
    use windows_sys::Win32::UI::Input::Ime::{
        GCS_COMPSTR, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
    };
    unsafe {
        let context = ImmGetContext(window);
        if context.is_null() {
            return false;
        }
        let active = ImmGetCompositionStringW(context, GCS_COMPSTR, null_mut(), 0) > 0;
        ImmReleaseContext(window, context);
        active
    }
}
fn key_event(host: Host, msg: &MSG) -> bool {
    if unsafe { msg.hwnd != host.root && IsChild(host.root, msg.hwnd) == 0 } {
        return false;
    }
    if msg.message == WM_MOUSEWHEEL {
        if dropdown_open(host) || msg.hwnd == item(host.root, OUTPUT) {
            return false;
        }
        let mut pt = msg.pt;
        unsafe {
            ScreenToClient(host.root, &mut pt);
        }
        let rail = current().rail;
        let a = if rail.w > 0 && pt.x < scale(rail.w) {
            Area::Rail
        } else {
            Area::Body
        };
        wheel(a, msg.wParam);
        return true;
    }
    if msg.message != WM_KEYDOWN || dropdown_open(host) || composing(msg.hwnd) {
        return false;
    }
    let id = unsafe { GetDlgCtrlID(msg.hwnd) };
    match msg.wParam as u16 {
        VK_TAB => tab(unsafe { GetKeyState(VK_SHIFT as i32) < 0 }),
        VK_ESCAPE => actions::enqueue(host.root, if busy() { Tap::Cancel } else { Tap::Back }),
        VK_RETURN if id >= BASE => unsafe {
            SendMessageW(msg.hwnd, BM_CLICK, 0, 0);
        },
        VK_RETURN if id != OUTPUT => {
            if let Some(b) = current()
                .buttons
                .iter()
                .find(|b| b.area == Area::Body && b.enabled && b.style == Style::Main)
                && !matches!(
                    b.tap,
                    Tap::Run(DELETE_CONFIRM | REMOVE | 221 | RESTORE_SNAPSHOT)
                )
            {
                actions::enqueue(host.root, b.tap.clone())
            }
        }
        VK_PRIOR | VK_NEXT if id != OUTPUT => {
            let height = (current().main.h - 44).max(70);
            scroll_to(
                Area::Body,
                OFFSET.get()
                    + if msg.wParam as u16 == VK_PRIOR {
                        -height
                    } else {
                        height
                    },
            );
        }
        _ => return false,
    }
    true
}
pub(in crate::control) fn dispatch(h: HWND) {
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if HOST.get().is_some_and(|host| key_event(host, &msg)) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if matches!(msg.message, WM_LBUTTONUP | WM_KEYUP | WM_CANCELMODE) {
                force_after_input(h);
            }
        }
    }
}
