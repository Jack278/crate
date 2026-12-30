//! Small windows with text fields and buttons.
//!
//! A `Sheet` says what is in the window and what its buttons do. The form takes
//! care of typing, the keyboard and drawing. It keeps itself alive until it is
//! closed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::edit::TextField;
use crate_common::layout::{scale, Rect};
use crate_win::draw::{Factory, Font, Painter};
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, OwnedWindow, Pointer, Window};
use crate_win::{monitor, Result};

use crate::{typing, Element, Stack, Widget};

pub const FORM_CLASS: &str = "Crate.Form";

#[derive(Debug, Clone)]
pub enum Act<A> {
    /// Type in this field.
    Type(usize),
    Do(A),
}

/// Where a sheet puts its contents, in 96-DPI units.
pub struct Page<A> {
    stack: Stack<Act<A>>,
    pub theme: Theme,
    pub width: i32,
    pub height: i32,
    fields: Vec<TextField>,
    active: Option<usize>,
}

/// Left, top, width and height.
pub type Spot = (i32, i32, i32, i32);

impl<A> Page<A> {
    pub fn place(&mut self, at: Spot, widget: Widget, action: Option<A>) {
        let area = self.stack.rect(at.0, at.1, at.2, at.3);
        self.stack.place(area, widget, action.map(Act::Do));
    }

    pub fn text(&mut self, at: Spot, text: impl Into<String>, font: Font, muted: bool) {
        let text = text.into();
        self.place(at, Widget::Text { text, font, muted }, None);
    }

    pub fn button(&mut self, at: Spot, text: &str, strong: bool, action: Option<A>) {
        let text = text.to_string();
        self.place(at, Widget::Button { text, strong }, action);
    }

    /// The text field with this number.
    pub fn field(&mut self, at: Spot, number: usize, hint: &'static str) {
        let area = self.stack.rect(at.0, at.1, at.2, at.3);
        let widget = Widget::Edit {
            field: self.fields.get(number).cloned().unwrap_or_default(),
            hint,
            active: self.active == Some(number),
        };
        self.stack.place(area, widget, Some(Act::Type(number)));
    }
}

/// What a sheet can do to its window.
pub trait Host {
    fn close(&self);
    /// Build the contents again.
    fn refresh(&self);
    fn text(&self, field: usize) -> String;
    fn set_text(&self, field: usize, text: &str);
    fn window(&self) -> Window;
}

pub trait Sheet: 'static {
    type Action: Clone + 'static;

    fn title(&self) -> String;
    fn size(&self) -> (i32, i32);
    /// What is in the text fields at first.
    fn fields(&self) -> Vec<String> {
        Vec::new()
    }
    fn build(&self, texts: &[String], page: &mut Page<Self::Action>);
    fn act(&self, action: Self::Action, host: &dyn Host);
    /// What the Enter key does.
    fn enter(&self) -> Option<Self::Action> {
        None
    }
    /// The mouse wheel turned: positive is up, in rows.
    fn wheel(&self, _rows: i32) {}
    /// Called once the window is gone.
    fn closed(&self) {}
}

struct Form<S: Sheet> {
    factory: Factory,
    painter: Painter,
    theme: Cell<Theme>,
    sheet: S,
    fields: RefCell<Vec<TextField>>,
    active: Cell<Option<usize>>,
    elements: RefCell<Vec<Element<Act<S::Action>>>>,
    hover: Cell<Option<usize>>,
    /// The control that the Tab key moved to.
    focus: Cell<Option<usize>>,
    selecting: Cell<bool>,
    window: Cell<Option<Window>>,
}

thread_local! {
    static OPEN: RefCell<Vec<OwnedWindow>> = const { RefCell::new(Vec::new()) };
}

/// How many forms are open.
pub fn count() -> usize {
    OPEN.with_borrow(Vec::len)
}

/// Use other colours in every open form from now on.
pub fn refresh_all() {
    OPEN.with_borrow(|all| all.iter().for_each(|w| w.redraw()));
}

fn forget(window: &Window) -> bool {
    let found = OPEN.with_borrow_mut(|all| {
        let at = all.iter().position(|w| **w == *window)?;
        Some(all.swap_remove(at))
    });
    // Dropped here, after the borrow, because it sends messages.
    found.is_some()
}

/// Open a form over the middle of `owner`.
pub fn open<S: Sheet>(factory: &Factory, theme: Theme, owner: &Window, sheet: S) -> Result<Window> {
    let fields: Vec<TextField> = sheet
        .fields()
        .iter()
        .map(|text| {
            let mut field = TextField::new(text);
            field.select_all();
            field
        })
        .collect();
    let title = sheet.title();
    let size = sheet.size();
    let form = Rc::new(Form {
        factory: factory.clone(),
        painter: Painter::default(),
        theme: Cell::new(theme),
        sheet,
        active: Cell::new((!fields.is_empty()).then_some(0)),
        fields: RefCell::new(fields),
        elements: RefCell::default(),
        hover: Cell::new(None),
        focus: Cell::new(None),
        selecting: Cell::new(false),
        window: Cell::new(None),
    });
    let over = owner.area();
    let monitors = monitor::all();
    let (x, y) = (over.left + over.width() / 2, over.top + over.height() / 2);
    let on = monitors.iter().find(|m| m.area.contains(x, y));
    let work = on.or(monitors.first()).map_or(over, |m| m.work);
    let start = Rect {
        left: x.clamp(work.left, work.right - 1),
        top: y.clamp(work.top, work.bottom - 1),
        right: x + 1,
        bottom: y + 1,
    };
    let window = window::create(
        FORM_CLASS,
        Kind::App,
        start,
        factory.composited(),
        form.clone(),
    )?;
    let handle = *window;
    form.window.set(Some(handle));
    window.set_owner(owner);
    window.set_title(&title);
    window.dark_title_bar(theme.dark);
    form.build();
    let dpi = window.dpi();
    // Keep inside the screen if the owner is close to its edge.
    let (w, h) = (scale(size.0, dpi), scale(size.1, dpi) + scale(32, dpi));
    let fit = |middle: i32, length: i32, from: i32, to: i32| {
        (middle - length / 2).clamp(from, (to - length).max(from))
    };
    let left = fit(x, w, work.left, work.right);
    let top = fit(y, h, work.top, work.bottom);
    let area = Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    };
    window.open_centred((scale(size.0, dpi), scale(size.1, dpi)), area);
    window.focus();
    OPEN.with_borrow_mut(|all| all.push(window));
    Ok(handle)
}

impl<S: Sheet> Form<S> {
    fn dpi(&self) -> u32 {
        self.window.get().map_or(96, |w| w.dpi())
    }

    fn texts(&self) -> Vec<String> {
        self.fields.borrow().iter().map(TextField::text).collect()
    }

    fn build(&self) {
        let (width, height) = self.sheet.size();
        let mut page = Page {
            stack: Stack::new(self.dpi(), width),
            theme: self.theme.get(),
            width,
            height,
            fields: self.fields.borrow().clone(),
            active: self.active.get(),
        };
        self.sheet.build(&self.texts(), &mut page);
        self.elements.replace(page.stack.elements);
        if let Some(window) = self.window.get() {
            window.redraw();
        }
    }

    fn act(&self, act: Act<S::Action>) {
        match act {
            Act::Type(field) => {
                self.active.set(Some(field));
                self.build();
            }
            Act::Do(action) => self.sheet.act(action, self),
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        crate::hit(&self.elements.borrow(), x, y)
    }

    fn act_at(&self, at: Option<usize>) {
        let act = at.and_then(|i| self.elements.borrow().get(i)?.action.clone());
        if let Some(act) = act {
            self.act(act);
        }
    }

    fn step(&self, back: bool) {
        let elements = self.elements.borrow();
        let controls: Vec<usize> = (0..elements.len())
            .filter(|&i| elements[i].action.is_some())
            .collect();
        if controls.is_empty() {
            return;
        }
        let typing = |i: usize| match elements[i].action {
            Some(Act::Type(n)) => Some(n),
            _ => None,
        };
        let now = self.focus.get().or_else(|| {
            let active = self.active.get()?;
            controls
                .iter()
                .copied()
                .find(|i| typing(*i) == Some(active))
        });
        let count = controls.len();
        let at = controls.iter().position(|i| Some(*i) == now);
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => (at + count - 1) % count,
        };
        let next = controls[next];
        let field = typing(next);
        drop(elements);
        self.focus.set(field.is_none().then_some(next));
        self.active.set(field);
        if let Some(n) = field {
            if let Some(field) = self.fields.borrow_mut().get_mut(n) {
                field.select_all();
            }
        }
        self.build();
    }

    fn place_cursor(&self, x: i32, y: i32, select: bool) {
        let area = {
            let elements = self.elements.borrow();
            let typing = |e: &&Element<Act<S::Action>>| match e.action {
                Some(Act::Type(n)) => Some(n) == self.active.get(),
                _ => false,
            };
            let Some(e) = elements.iter().find(typing) else {
                return;
            };
            if !select && !e.area.contains(x, y) {
                return;
            }
            e.area
        };
        let (dpi, active) = (self.dpi(), self.active.get());
        if let Some(field) = active.and_then(|n| self.fields.borrow_mut().get_mut(n).cloned()) {
            let words = crate::field_words(area, dpi);
            let at = typing::place_at(&self.factory, &field, words, x, dpi);
            if let Some(n) = active {
                self.fields.borrow_mut()[n].place(at, select);
            }
        }
        self.build();
    }

    fn paint(&self, window: &Window) {
        let (theme, dpi) = (self.theme.get(), self.dpi());
        let elements = self.elements.borrow();
        let _ = self
            .painter
            .paint(&self.factory, window, dpi, theme.panel, |c| {
                crate::draw(c, &theme, dpi, &elements, self.hover.get());
                if let Some(e) = self.focus.get().and_then(|i| elements.get(i)) {
                    let ring = e.area.inset(-scale(3, dpi));
                    c.outline(ring, scale(8, dpi) as f32, scale(2, dpi) as f32, theme.text);
                }
            });
    }

    fn key(&self, window: &Window, key: Key, ctrl: bool, shift: bool) -> bool {
        match key {
            Key::Escape => {
                self.close();
                return true;
            }
            Key::Tab => {
                self.step(shift);
                return true;
            }
            Key::Enter => {
                match (self.focus.get(), self.sheet.enter()) {
                    (Some(focus), _) => self.act_at(Some(focus)),
                    (None, Some(action)) => self.sheet.act(action, self),
                    _ => {}
                }
                return true;
            }
            Key::Space if self.focus.get().is_some() => {
                self.act_at(self.focus.get());
                return true;
            }
            _ => {}
        }
        let typed = match self.active.get() {
            Some(n) => match self.fields.borrow_mut().get_mut(n) {
                Some(field) => typing::key(window, field, key, ctrl, shift),
                None => typing::Typed::Nothing,
            },
            None => typing::Typed::Nothing,
        };
        if typed != typing::Typed::Nothing {
            self.build();
        }
        typed != typing::Typed::Nothing
    }
}

impl<S: Sheet> Host for Form<S> {
    fn close(&self) {
        if let Some(window) = self.window.get() {
            window.close();
        }
    }

    fn refresh(&self) {
        self.build();
    }

    fn text(&self, field: usize) -> String {
        let fields = self.fields.borrow();
        fields.get(field).map(TextField::text).unwrap_or_default()
    }

    fn set_text(&self, field: usize, text: &str) {
        let mut fields = self.fields.borrow_mut();
        if fields.len() <= field {
            fields.resize_with(field + 1, TextField::default);
        }
        fields[field] = TextField::new(text);
    }

    fn window(&self) -> Window {
        // Set before anything can call this.
        self.window.get().unwrap_or_else(Window::none)
    }
}

const WM_DESTROY: u32 = 2;

impl<S: Sheet> Handler for Form<S> {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Paint => self.paint(window),
            Message::MouseMove { x, y } => {
                if self.selecting.get() {
                    self.place_cursor(x, y, true);
                    return Some(0);
                }
                let hit = self.at(x, y);
                let typing = hit.is_some_and(|i| {
                    let elements = self.elements.borrow();
                    matches!(elements[i].action, Some(Act::Type(_)))
                });
                window::set_pointer(if typing {
                    Pointer::Text
                } else {
                    Pointer::Arrow
                });
                if self.hover.replace(hit) != hit {
                    window.redraw();
                }
            }
            Message::MouseLeave => {
                window::set_pointer(Pointer::Arrow);
                if self.hover.take().is_some() {
                    window.redraw();
                }
            }
            Message::LeftDown { x, y } | Message::DoubleClick { x, y } => {
                self.focus.set(None);
                let hit = self.at(x, y);
                self.act_at(hit);
                let typing = hit.is_some_and(|i| {
                    let elements = self.elements.borrow();
                    matches!(
                        elements.get(i).and_then(|e| e.action.as_ref()),
                        Some(Act::Type(_))
                    )
                });
                if typing {
                    self.selecting.set(true);
                    window.capture_mouse();
                    self.place_cursor(x, y, false);
                    if matches!(message, Message::DoubleClick { .. }) {
                        if let Some(n) = self.active.get() {
                            self.fields.borrow_mut()[n].select_all();
                        }
                        self.build();
                    }
                }
            }
            Message::LeftUp { .. } => {
                if self.selecting.take() {
                    window.release_mouse();
                }
            }
            Message::Wheel { delta, .. } => {
                self.sheet.wheel(if delta > 0 { 3 } else { -3 });
                self.build();
            }
            Message::KeyDown { key, ctrl, shift } => {
                if !self.key(window, key, ctrl, shift) {
                    return None;
                }
            }
            Message::Char(c) => {
                if let Some(n) = self.active.get() {
                    if let Some(field) = self.fields.borrow_mut().get_mut(n) {
                        field.insert(c.encode_utf8(&mut [0; 4]));
                    }
                    self.build();
                }
            }
            Message::DpiChange => {
                self.painter.release();
                self.build();
                let dpi = window.dpi();
                let (w, h) = self.sheet.size();
                window.open_centred((scale(w, dpi), scale(h, dpi)), window.area());
            }
            // Something the sheet was waiting for is ready.
            Message::Posted(_) => self.build(),
            Message::Close => {
                forget(window);
            }
            // Also comes when the owner is closed.
            Message::Other { id: WM_DESTROY, .. } => {
                forget(window);
                self.sheet.closed();
            }
            _ => return None,
        }
        Some(0)
    }
}
