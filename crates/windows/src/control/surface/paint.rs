use super::*;
use windows_sys::Win32::UI::Controls::ODS_HOTLIGHT;

#[derive(Clone, Copy)]
pub(super) struct Fonts {
    items: [HFONT; 6],
}
impl Fonts {
    pub(super) fn new() -> Self {
        Self {
            items: [
                font(13, 400),
                font(14, 400),
                font(15, 600),
                font(16, 650),
                font(23, 700),
                font(18, 700),
            ],
        }
    }
    pub(super) fn get(self, face: Face) -> HFONT {
        self.items[face as usize]
    }
    pub(super) fn release(self) {
        for f in self.items {
            unsafe {
                DeleteObject(f);
            }
        }
    }
}
pub(super) fn logical(px: i32) -> i32 {
    (px * 96 + DPI.load(Ordering::Relaxed) / 2) / DPI.load(Ordering::Relaxed).max(1)
}
pub(super) struct Measure {
    dc: HDC,
    win: HWND,
    fonts: Fonts,
    old: HGDIOBJ,
}
impl Measure {
    pub(super) fn new(h: Host) -> Self {
        unsafe {
            let dc = GetDC(h.root);
            let old = SelectObject(dc, h.fonts.get(Face::Body));
            Self {
                dc,
                win: h.root,
                fonts: h.fonts,
                old,
            }
        }
    }
    pub(super) fn width(&self, s: &str, face: Face) -> i32 {
        if s.is_empty() {
            return 0;
        }
        unsafe {
            SelectObject(self.dc, self.fonts.get(face));
            let mut r = RECT::default();
            DrawTextW(
                self.dc,
                wide(s).as_ptr(),
                -1,
                &mut r,
                DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE,
            );
            logical(r.right) + 3
        }
    }
    pub(super) fn height(&self, s: &str, face: Face, w: i32) -> i32 {
        if s.is_empty() {
            return 0;
        }
        unsafe {
            SelectObject(self.dc, self.fonts.get(face));
            let mut r = RECT {
                right: scale((w - 2).max(5)),
                ..Default::default()
            };
            DrawTextW(
                self.dc,
                wide(s).as_ptr(),
                -1,
                &mut r,
                DT_CALCRECT | DT_NOPREFIX | DT_WORDBREAK | DT_EDITCONTROL,
            );
            logical(r.bottom) + 2
        }
    }
}
impl Drop for Measure {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            ReleaseDC(self.win, self.dc);
        }
    }
}
fn fill(dc: HDC, r: RECT, c: u32) {
    unsafe {
        SetDCBrushColor(dc, c);
        FillRect(dc, &r, GetStockObject(DC_BRUSH));
    }
}
fn panel(dc: HDC, r: RECT, bg: u32, border: u32, radius: i32) {
    unsafe {
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(DC_PEN));
        SetDCBrushColor(dc, bg);
        SetDCPenColor(dc, border);
        let size = scale(radius * 2);
        RoundRect(dc, r.left, r.top, r.right, r.bottom, size, size);
    }
}
fn label(dc: HDC, fonts: Fonts, r: RECT, s: &str, face: Face, color: u32, format: u32) {
    if s.is_empty() {
        return;
    }
    let mut r = r;
    unsafe {
        SelectObject(dc, fonts.get(face));
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, format | DT_NOPREFIX);
    }
}
fn buffer(dc: HDC, w: i32, h: i32, render: impl FnOnce(HDC)) {
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let other = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        if bitmap.is_null() || other.is_null() {
            if !other.is_null() {
                DeleteDC(other);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            let old = SaveDC(dc);
            render(dc);
            RestoreDC(dc, old);
            return;
        }
        let old = SelectObject(other, bitmap);
        render(other);
        BitBlt(dc, 0, 0, w, h, other, 0, 0, SRCCOPY);
        SelectObject(other, old);
        DeleteObject(bitmap);
        DeleteDC(other);
    }
}

pub(super) fn canvas(win: HWND, a: Area) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(win, &mut ps);
        draw_canvas(dc, win, a);
        EndPaint(win, &ps);
    }
}
pub(super) fn draw_canvas(dc: HDC, win: HWND, a: Area) {
    unsafe {
        if let Some(host) = HOST.get() {
            let tree = current();
            let mut r = RECT::default();
            GetClientRect(win, &mut r);
            let offset = a.offset();
            buffer(dc, r.right, r.bottom, |mem| {
                fill(mem, r, if a == Area::Rail { SOFT } else { WHITE });
                if a == Area::Rail {
                    fill(
                        mem,
                        RECT {
                            left: r.right - 1,
                            ..r
                        },
                        LINE,
                    )
                }
                for d in tree.drawings.iter().filter(|d| d.area == a) {
                    let pos = d.pos.win(offset);
                    if pos.bottom < 0 || pos.top > r.bottom {
                        continue;
                    }
                    match &d.ink {
                        Ink::Label(s, face, color, format) => {
                            label(mem, host.fonts, pos, s, *face, *color, *format)
                        }
                        Ink::Panel(bg, border, round) => panel(mem, pos, *bg, *border, *round),
                        Ink::Line(color) => fill(mem, pos, *color),
                        Ink::Meter(rad, on) => {
                            let c = if *on { TEAL } else { LINE };
                            panel(mem, pos, c, c, *rad)
                        }
                    }
                }
                if a == Area::Body {
                    let focused = GetFocus();
                    if let Some(f) = tree.fields.iter().find(|f| {
                        let edit = item(host.root, f.id);
                        !edit.is_null() && (edit == focused || IsChild(edit, focused) != 0)
                    }) {
                        let mut pos = f.pos.win(offset);
                        InflateRect(&mut pos, 1, 1);
                        SelectObject(mem, GetStockObject(NULL_BRUSH));
                        SelectObject(mem, GetStockObject(DC_PEN));
                        SetDCPenColor(mem, TEAL);
                        RoundRect(
                            mem,
                            pos.left,
                            pos.top,
                            pos.right,
                            pos.bottom,
                            scale(14),
                            scale(14),
                        );
                    }
                }
            });
        }
    }
}

pub(super) fn button(draw: &DRAWITEMSTRUCT) {
    let Some(host) = HOST.get() else { return };
    let tree = current();
    let Some(b) = tree.buttons.get(draw.CtlID as usize - BASE as usize) else {
        return;
    };
    let r = draw.rcItem;
    let w = logical(r.right - r.left);
    let h = logical(r.bottom - r.top);
    let enabled = b.enabled && draw.itemState & ODS_DISABLED == 0;
    let pressed = enabled && draw.itemState & ODS_SELECTED != 0;
    let focus = enabled && draw.itemState & ODS_FOCUS != 0;
    let hot = enabled && draw.itemState & ODS_HOTLIGHT != 0;
    let fg = |v| if enabled { v } else { rgb(135, 147, 157) };
    buffer(draw.hDC, r.right - r.left, r.bottom - r.top, |dc| {
        let base = if b.area == Area::Rail { SOFT } else { WHITE };
        fill(dc, r, base);
        let line = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let txt = |p: Box2, s: &str, face: Face, c: u32, flags: u32| {
            label(dc, host.fonts, p.win(0), s, face, fg(c), flags)
        };
        let tag =
            |p: Box2, bg: u32, stroke: u32, radius: i32| panel(dc, p.win(0), bg, stroke, radius);
        let hint = if pressed {
            rgb(212, 237, 231)
        } else if hot {
            rgb(234, 244, 242)
        } else {
            base
        };
        match b.style {
            Style::Brand => {
                let top = (h - 32) / 2;
                if pressed || hot {
                    tag(rect(0, 0, w, h), hint, hint, 7)
                }
                unsafe {
                    DrawIconEx(
                        dc,
                        scale(4),
                        scale(top),
                        host.logo,
                        scale(32),
                        scale(32),
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                }
                txt(rect(45, 0, w - 45, h), &b.text, Face::Brand, DARK, line);
            }
            Style::Nav(selected) | Style::Choice(selected) => {
                let is_nav = matches!(b.style, Style::Nav(_));
                let bg = if selected {
                    if is_nav { WHITE } else { PALE }
                } else {
                    hint
                };
                let edge = if selected {
                    if is_nav { rgb(199, 220, 219) } else { TEAL }
                } else if is_nav {
                    bg
                } else {
                    LINE
                };
                tag(rect(0, 0, w, h), bg, edge, 10);
                let mut x = 12;
                if !b.mark.is_empty() {
                    let bw = if is_nav { 39 } else { 46 };
                    tag(
                        rect(10, (h - 34) / 2, bw, 34),
                        if selected { PALE } else { SOFT },
                        if selected { PALE } else { LINE },
                        7,
                    );
                    txt(
                        rect(10, (h - 34) / 2, bw, 34),
                        &b.mark,
                        Face::Small,
                        if selected { TEAL } else { DIM },
                        line | DT_CENTER,
                    );
                    x += bw + 9;
                }
                if b.note.is_empty() {
                    txt(
                        rect(x, 0, w - x - 9, h),
                        &b.text,
                        Face::Strong,
                        if selected { TEAL } else { DARK },
                        line,
                    );
                } else {
                    txt(
                        rect(x, 9, w - x - 10, 22),
                        &b.text,
                        Face::Strong,
                        DARK,
                        line,
                    );
                    txt(
                        rect(x, 32, w - x - 10, h - 38),
                        &b.note,
                        if is_nav { Face::Small } else { Face::Body },
                        if selected { TEAL } else { DIM },
                        if is_nav { line } else { DT_WORDBREAK },
                    );
                }
            }
            Style::Tile => {
                tag(
                    rect(0, 0, w, h),
                    hint,
                    if pressed || hot { TEAL } else { LINE },
                    10,
                );
                let x = if b.mark.is_empty() { 16 } else { 82 };
                if !b.mark.is_empty() {
                    tag(rect(14, (h - 41) / 2, 55, 41), PALE, PALE, 9);
                    txt(
                        rect(14, (h - 41) / 2, 55, 41),
                        &b.mark,
                        Face::Strong,
                        TEAL,
                        line | DT_CENTER,
                    );
                }
                if b.note.is_empty() {
                    txt(rect(x, 0, w - x - 38, h), &b.text, Face::Strong, DARK, line)
                } else {
                    txt(
                        rect(x, 11, w - x - 36, 23),
                        &b.text,
                        Face::Strong,
                        DARK,
                        line,
                    );
                    txt(
                        rect(x, 37, w - x - 36, h - 40),
                        &b.note,
                        Face::Body,
                        DIM,
                        DT_WORDBREAK,
                    );
                }
                txt(
                    rect(w - 34, 0, 28, h),
                    "›",
                    Face::Title,
                    TEAL,
                    line | DT_CENTER,
                );
            }
            Style::Switch(on) => {
                let c = if on { TEAL } else { rgb(115, 130, 141) };
                tag(rect(3, (h - 22) / 2, 40, 22), fg(c), fg(c), 11);
                tag(
                    rect(if on { 23 } else { 6 }, (h - 16) / 2, 16, 16),
                    WHITE,
                    WHITE,
                    8,
                );
                txt(
                    rect(50, 0, w - 50, h),
                    if on {
                        t("켜짐", "On")
                    } else {
                        t("꺼짐", "Off")
                    },
                    Face::Strong,
                    c,
                    line,
                );
            }
            Style::Status(ok) => {
                let c = if ok { TEAL } else { AMBER };
                tag(rect(4, (h - 7) / 2, 7, 7), c, c, 4);
                txt(rect(17, 0, w - 17, h), &b.text, Face::Body, c, line);
            }
            Style::Fold(open) => {
                if pressed || hot {
                    tag(rect(0, 0, w, h), hint, hint, 6)
                }
                txt(
                    rect(3, 0, 18, h),
                    if open { "−" } else { "+" },
                    Face::Brand,
                    TEAL,
                    line,
                );
                txt(rect(24, 0, w - 24, h), &b.text, Face::Body, TEAL, line);
            }
            Style::Check(on) => {
                let edge = if on { TEAL } else { rgb(130, 149, 161) };
                tag(
                    rect(3, (h - 18) / 2, 18, 18),
                    if on { fg(TEAL) } else { WHITE },
                    fg(edge),
                    4,
                );
                if on {
                    txt(
                        rect(2, 0, 20, h),
                        "✓",
                        Face::Strong,
                        WHITE,
                        line | DT_CENTER,
                    )
                }
                txt(
                    rect(31, 5, w - 34, h - 8),
                    &b.text,
                    Face::Body,
                    DARK,
                    DT_WORDBREAK | DT_EDITCONTROL,
                );
            }
            Style::Foot(error, working) => {
                let (bg, c) = if error {
                    (WARM, RED)
                } else if working || !b.note.is_empty() {
                    (PALE, TEAL)
                } else {
                    (SOFT, DIM)
                };
                fill(dc, r, bg);
                fill(dc, rect(0, 0, w, 1).win(0), LINE);
                let gap = if b.note.is_empty() { 16 } else { 91 };
                txt(rect(17, 0, w - gap - 17, h), &b.text, Face::Small, c, line);
                if !b.note.is_empty() {
                    txt(
                        rect(w - 86, 0, 68, h),
                        &b.note,
                        Face::Small,
                        c,
                        line | DT_RIGHT,
                    );
                }
            }
            Style::Normal | Style::Main | Style::Link | Style::Danger => {
                let (bg, edge, c) = match b.style {
                    Style::Main if !enabled => (rgb(224, 233, 232), LINE, WHITE),
                    Style::Main => (
                        if pressed {
                            DARK
                        } else if hot {
                            rgb(14, 83, 75)
                        } else {
                            TEAL
                        },
                        TEAL,
                        WHITE,
                    ),
                    Style::Danger => (
                        if hot || pressed { WARM } else { WHITE },
                        rgb(241, 203, 195),
                        RED,
                    ),
                    Style::Link => (hint, hint, TEAL),
                    _ => (hint, if hot { TEAL } else { LINE }, DARK),
                };
                tag(rect(0, 0, w, h), bg, edge, 8);
                txt(
                    rect(4, i32::from(pressed), w - 8, h - 1),
                    &b.text,
                    Face::Strong,
                    c,
                    line | DT_CENTER,
                );
            }
        }
        if focus && draw.itemState & windows_sys::Win32::UI::Controls::ODS_NOFOCUSRECT == 0 {
            let mut focus = r;
            unsafe {
                InflateRect(&mut focus, -scale(3), -scale(3));
                DrawFocusRect(dc, &focus);
            }
        }
    });
}
