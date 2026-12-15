use super::*;
pub(super) const TEAL: u32 = rgb(15, 99, 89);
pub(super) const DARK: u32 = rgb(17, 32, 44);
pub(super) const DIM: u32 = rgb(80, 96, 110);
pub(super) const WHITE: u32 = rgb(255, 255, 255);
pub(super) const LINE: u32 = rgb(221, 229, 233);
pub(super) const PALE: u32 = rgb(231, 246, 242);
pub(super) const SOFT: u32 = rgb(245, 248, 249);
pub(super) const RED: u32 = rgb(166, 56, 32);
pub(super) const AMBER: u32 = rgb(139, 77, 10);
pub(super) const WARM: u32 = rgb(255, 247, 231);
pub(super) const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

#[derive(PartialEq, Clone, Copy, Debug, Default)]
pub(super) struct Box2 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
pub(super) fn rect(x: i32, y: i32, w: i32, h: i32) -> Box2 {
    Box2 {
        x,
        y,
        w: w.max(1),
        h: h.max(1),
    }
}
impl Box2 {
    pub fn win(self, top: i32) -> RECT {
        RECT {
            left: scale(self.x),
            top: scale(self.y - top),
            right: scale(self.x + self.w),
            bottom: scale(self.y + self.h - top),
        }
    }
    pub fn end(self) -> i32 {
        self.y + self.h
    }
}
#[derive(PartialEq, Clone, Copy, Debug)]
pub(super) enum Face {
    Small,
    Body,
    Strong,
    Section,
    Title,
    Brand,
}
#[derive(PartialEq, Clone, Copy, Debug, Default)]
pub(super) enum Style {
    #[default]
    Normal,
    Main,
    Link,
    Danger,
    Brand,
    Nav(bool),
    Tile,
    Choice(bool),
    Switch(bool),
    Fold(bool),
    Status(bool),
    Foot(bool, bool),
    Check(bool),
}
#[derive(PartialEq, Clone, Debug)]
pub(super) struct Button {
    pub area: Area,
    pub pos: Box2,
    pub text: String,
    pub note: String,
    pub mark: String,
    pub style: Style,
    pub tap: Tap,
    pub enabled: bool,
}
impl Button {
    pub fn caption(&self) -> String {
        let mut name = self.text.clone();
        if !self.note.is_empty() {
            name.push_str("   ");
            name.push_str(&self.note)
        }
        if let Style::Switch(on) | Style::Check(on) = self.style {
            name.push_str(if on {
                t(" 켜짐", " on")
            } else {
                t(" 꺼짐", " off")
            })
        }
        name
    }
}
#[derive(PartialEq, Clone, Debug)]
pub(super) enum Ink {
    Label(String, Face, u32, u32),
    Panel(u32, u32, i32),
    Line(u32),
    Meter(i32, bool),
}
#[derive(PartialEq, Clone, Debug)]
pub(super) struct Drawing {
    pub area: Area,
    pub pos: Box2,
    pub ink: Ink,
}
#[derive(PartialEq, Clone, Debug)]
pub(super) struct Entry {
    pub id: i32,
    pub pos: Box2,
    pub combo: bool,
    pub label: String,
}
#[derive(PartialEq, Debug, Default)]
pub(super) struct Tree {
    pub key: (i32, Screen, String, u8),
    pub main: Box2,
    pub rail: Box2,
    pub rail_end: i32,
    pub main_end: i32,
    pub drawings: Vec<Drawing>,
    pub buttons: Vec<Button>,
    pub fields: Vec<Entry>,
    pub busy: bool,
}
impl Tree {
    pub fn limit(&self, a: Area) -> i32 {
        match a {
            Area::Rail => self.rail_end - self.rail.h,
            Area::Body => self.main_end - self.main.h,
            Area::Window => 0,
        }
        .max(0)
    }
    pub fn button(&mut self, area: Area, pos: Box2, b: Btn) {
        let enabled = b.enabled && (!self.busy || b.tap == Tap::Cancel);
        self.buttons.push(Button {
            area,
            pos,
            text: b.text,
            note: b.note,
            mark: b.mark,
            style: b.style,
            tap: b.tap,
            enabled,
        });
    }
    pub fn ink(&mut self, a: Area, pos: Box2, ink: Ink) {
        self.drawings.push(Drawing { area: a, pos, ink })
    }
}
pub(super) struct Btn {
    pub text: String,
    pub note: String,
    pub mark: String,
    pub style: Style,
    pub tap: Tap,
    pub enabled: bool,
}
impl Btn {
    pub fn style(mut self, s: Style) -> Self {
        self.style = s;
        self
    }
    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.note = n.into();
        self
    }
    pub fn mark(mut self, m: impl Into<String>) -> Self {
        self.mark = m.into();
        self
    }
    pub fn main(self) -> Self {
        self.style(Style::Main)
    }
    pub fn link(self) -> Self {
        self.style(Style::Link)
    }
    pub fn danger(self) -> Self {
        self.style(Style::Danger)
    }
    pub fn when(mut self, enable: bool) -> Self {
        self.enabled &= enable;
        self
    }
}
pub(super) fn btn(s: impl Into<String>, tap: Tap) -> Btn {
    Btn {
        text: s.into(),
        note: String::new(),
        mark: String::new(),
        style: Style::Normal,
        tap,
        enabled: true,
    }
}
pub(super) fn go(label: impl Into<String>, id: i32) -> Btn {
    btn(label, Tap::Run(id))
}
pub(super) fn show(label: impl Into<String>, screen: Screen) -> Btn {
    btn(label, Tap::View(screen))
}
pub(super) fn back_btn() -> Btn {
    btn(t("돌아가기", "Back"), Tap::Back)
}
pub(super) fn status_btn(txt: impl Into<String>, good: bool) -> Btn {
    btn(txt, Tap::None).style(Style::Status(good))
}
pub(super) fn toggle(label: &str, on: bool, tap: Tap) -> Btn {
    btn(label, tap).style(Style::Switch(on))
}

pub(super) struct Flow<'a> {
    pub h: HWND,
    pub ui: &'a State,
    pub live: &'a desktop::View,
    pub tree: &'a mut Tree,
    pub dim: &'a paint::Measure,
    pub x: i32,
    pub w: i32,
    pub y: i32,
}
impl Flow<'_> {
    pub fn cmd(&self, label: impl Into<String>, id: i32) -> Btn {
        go(label, id).when(ready(self.h, id))
    }
    pub fn field(&self, id: i32) -> String {
        text(self.h, id)
    }
    pub fn ink(&mut self, b: Box2, ink: Ink) {
        self.tree.ink(Area::Body, b, ink)
    }
    pub fn label(&mut self, pos: Box2, s: impl Into<String>, face: Face, color: u32) {
        self.ink(
            pos,
            Ink::Label(
                s.into(),
                face,
                color,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            ),
        )
    }
    pub fn put(&mut self, pos: Box2, button: Btn) {
        let ctrl = match &button.tap {
            Tap::Run(id) | Tap::Open(id, _) => Some(*id),
            _ => None,
        };
        let ok = ctrl.is_none_or(|id| ready(self.h, id));
        self.tree.button(Area::Body, pos, button.when(ok))
    }
    pub fn width(&self, b: &Btn) -> i32 {
        let base = self.dim.width(&b.text, Face::Strong);
        match b.style {
            Style::Switch(_) => 89,
            Style::Link => base + 14,
            Style::Status(_) => base + 28,
            _ => base + 30,
        }
        .max(54)
        .min(self.w)
    }
    pub fn line(&mut self) {
        self.ink(rect(self.x, self.y, self.w, 1), Ink::Line(LINE));
        self.y += 1;
    }
    pub fn head(&mut self, context: &str, title: &str, end: Option<Btn>) {
        let width = end.as_ref().map(|b| self.width(b)).unwrap_or_default();
        let stack = end.is_some() && self.dim.width(title, Face::Title) + width + 20 > self.w;
        let w = if stack || end.is_none() {
            self.w
        } else {
            self.w - width - 12
        };
        if !context.is_empty() {
            self.label(rect(self.x, self.y, w, 19), context, Face::Small, DIM);
            self.y += 21
        }
        let top = self.y;
        let title_h = self.dim.height(title, Face::Title, w).max(32);
        self.ink(
            rect(self.x, top, w, title_h),
            Ink::Label(
                title.into(),
                Face::Title,
                DARK,
                DT_WORDBREAK | DT_EDITCONTROL,
            ),
        );
        self.y += title_h + 12;
        if let Some(btn) = end {
            if stack {
                self.buttons(vec![btn]);
            } else {
                self.put(
                    rect(
                        self.x + self.w - width,
                        top - if context.is_empty() { 0 } else { 10 },
                        width,
                        36,
                    ),
                    btn,
                );
            }
        }
        self.y += 4;
    }
    pub fn heading(&mut self, title: &str) {
        self.y += 10;
        self.label(rect(self.x, self.y, self.w, 25), title, Face::Section, DARK);
        self.y += 32;
    }
    pub fn hint(&mut self, body: &str) {
        if body.trim().is_empty() {
            return;
        }
        let height = self.dim.height(body, Face::Body, self.w).max(19);
        self.ink(
            rect(self.x, self.y + 3, self.w, height),
            Ink::Label(body.into(), Face::Body, DIM, DT_WORDBREAK | DT_EDITCONTROL),
        );
        self.y += height + 12;
    }
    pub fn notice(&mut self, title: &str, body: &str, warn: bool) {
        let w = self.w - 32;
        let th = if title.is_empty() {
            0
        } else {
            self.dim.height(title, Face::Strong, w).max(20) + 4
        };
        let dh = if body.is_empty() {
            0
        } else {
            self.dim.height(body, Face::Body, w).max(19)
        };
        self.ink(
            rect(self.x, self.y, self.w, th + dh + 26),
            Ink::Panel(
                if warn { WARM } else { SOFT },
                if warn { rgb(242, 221, 179) } else { LINE },
                10,
            ),
        );
        self.y += 12;
        if th > 0 {
            self.ink(
                rect(self.x + 16, self.y, w, th),
                Ink::Label(
                    title.into(),
                    Face::Strong,
                    if warn { AMBER } else { DARK },
                    DT_WORDBREAK,
                ),
            );
            self.y += th
        }
        if dh > 0 {
            self.ink(
                rect(self.x + 16, self.y, w, dh),
                Ink::Label(body.into(), Face::Body, DIM, DT_WORDBREAK),
            );
            self.y += dh
        }
        self.y += 24;
    }
    pub fn buttons(&mut self, items: Vec<Btn>) {
        if items.is_empty() {
            return;
        }
        let mut line = Vec::new();
        let mut used = 0;
        for b in items {
            let w = self.width(&b);
            if used > 0 && used + 8 + w > self.w {
                self.finish_row(line, used);
                line = Vec::new();
                used = 0
            }
            if used != 0 {
                used += 8
            }
            used += w;
            line.push((b, w));
        }
        self.finish_row(line, used);
    }
    fn finish_row(&mut self, row: Vec<(Btn, i32)>, used: i32) {
        let mut x = self.x + self.w - used;
        for (b, w) in row {
            self.put(rect(x, self.y + 5, w, 37), b);
            x += w + 8
        }
        self.y += 50;
    }
    pub fn row(&mut self, title: &str, note: &str, buttons: Vec<Btn>) {
        let used = buttons.iter().map(|b| self.width(b)).sum::<i32>()
            + 8 * (buttons.len() as i32 - 1).max(0);
        let min_label = self.dim.width(title, Face::Strong).clamp(90, 240);
        let stack = !buttons.is_empty() && used + min_label + 20 > self.w;
        let w = if stack || buttons.is_empty() {
            self.w
        } else {
            self.w - used - 16
        };
        let top = self.y;
        let ht = self.dim.height(title, Face::Strong, w).max(20);
        let hn = if note.trim().is_empty() {
            0
        } else {
            self.dim.height(note, Face::Body, w).max(18) + 4
        };
        let compact = matches!(page(), DASH | CLIENTS) && self.ui.screen == Screen::Main;
        let height = if compact {
            (ht + hn + 8).max(51)
        } else {
            (ht + hn + 21).max(55)
        };
        self.y += (height - ht - hn) / 2;
        self.ink(
            rect(self.x, self.y, w, ht),
            Ink::Label(title.into(), Face::Strong, DARK, DT_WORDBREAK),
        );
        self.y += ht;
        if hn > 0 {
            self.ink(
                rect(self.x, self.y + 4, w, hn - 3),
                Ink::Label(note.into(), Face::Body, DIM, DT_WORDBREAK),
            );
            self.y += hn;
        }
        if stack {
            self.buttons(buttons)
        } else {
            let mut x = self.x + self.w - used;
            for b in buttons {
                let bw = self.width(&b);
                self.put(rect(x, top + (height - 36) / 2, bw, 36), b);
                x += bw + 8
            }
            self.y = top + height;
        }
        self.line();
    }
    pub fn tile(&mut self, b: Btn) {
        let with_note = !b.note.is_empty();
        let w = self.w - if b.mark.is_empty() { 58 } else { 118 };
        let h = if with_note {
            (self.dim.height(&b.note, Face::Body, w) + 53).max(75)
        } else {
            54
        };
        let style = if matches!(b.style, Style::Choice(_)) {
            b.style
        } else {
            Style::Tile
        };
        self.put(rect(self.x, self.y, self.w, h), b.style(style));
        self.y += h + 10;
    }
    pub fn fold(&mut self, id: u32, title: &str) -> bool {
        let on = self.ui.expanded(id);
        self.put(
            rect(self.x, self.y + 2, self.w, 36),
            btn(title, Tap::Fold(id)).style(Style::Fold(on)),
        );
        self.y += 41;
        on
    }
    pub fn check(&mut self, id: i32, title: &str) {
        let on = checked(self.h, id);
        self.check_custom(title, on, Tap::Toggle(id), ready(self.h, id))
    }
    pub fn check_custom(&mut self, title: &str, on: bool, action: Tap, enabled: bool) {
        let height = self.dim.height(title, Face::Body, self.w - 38).max(22) + 12;
        self.put(
            rect(self.x, self.y, self.w, height),
            btn(title, action).style(Style::Check(on)).when(enabled),
        );
        self.y += height + 3;
    }
    pub fn input(&mut self, id: i32, label: &str) {
        let combo = matches!(id, PC_TARGET | DEST | CHOOSE_MODEL | PROFILES);
        self.label(
            rect(self.x, self.y + 4, self.w, 23),
            label,
            Face::Strong,
            DARK,
        );
        self.y += 32;
        let p = rect(self.x, self.y, self.w, 37);
        self.ink(p, Ink::Panel(WHITE, rgb(194, 206, 211), 7));
        self.tree.fields.push(Entry {
            id,
            pos: p,
            combo,
            label: label.to_owned(),
        });
        self.y += 51;
    }
    pub fn info(&mut self, id: i32) {
        self.hint(&self.field(id))
    }
    pub fn readout(&mut self) {
        let p = rect(self.x, self.y, self.w, 205);
        self.tree.fields.push(Entry {
            id: OUTPUT,
            pos: p,
            combo: false,
            label: t("작업 결과", "Result").into(),
        });
        self.y += 214;
    }
    pub fn meter(&mut self, step: u8, total: i32) {
        let w = (self.w - (total - 1) * 6) / total;
        for i in 0..total {
            self.ink(
                rect(self.x + i * (w + 6), self.y, w, 5),
                Ink::Meter(3, i < (step as i32)),
            )
        }
        self.y += 20;
    }
}
