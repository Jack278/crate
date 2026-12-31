//! The menu of Windows and other programs, loaded in a process of its own.
//!
//! Showing that menu runs other companies' code. Some of it hangs and some of
//! it crashes, and neither may take a window of Crate along. So `HostedMenu`
//! starts a helper, `crate-files --shell-menu`, which loads the menu, sends
//! what is in it and later runs what was chosen. `host` is that helper.
//!
//! Both talk over the helper's standard input and output, in frames: a length
//! in four bytes, then that many bytes.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate_common::layout::Rect;
use windows::core::IUnknown;
use windows::Win32::System::Com::{CoCancelCall, CoEnableCallCancellation};
use windows::Win32::System::Ole::OleFlushClipboard;
use windows::Win32::System::Threading::{GetCurrentThreadId, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::{SHCreateThreadRef, SHSetInstanceExplorer, SHSetThreadRef};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, GetWindowThreadProcessId, IsWindowVisible,
};

use crate::com::Com;
use crate::draw::Image;
use crate::files::{ShellEntry, ShellMenu, ShellSub, ShellThen};
use crate::window::{self, Handler, Kind, Message, OwnedWindow, Poster, Window};
use crate::{monitor, process, Result};

/// The argument that makes `crate-files` a helper.
pub const HOST_ARGUMENT: &str = "--shell-menu";
const HOST_CLASS: &str = "Crate.ShellMenu";
/// No menu is anywhere near this large. Anything larger is a broken frame.
const MOST_BYTES: usize = 64 * 1024 * 1024;
/// How long a menu may take before Crate gives up on it.
const PATIENCE: Duration = Duration::from_secs(15);
/// How long one program may hold up the others while the menu loads.
const LOAD_LIMIT: Duration = Duration::from_secs(2);
/// How long a chosen command may keep the helper waiting for another process.
/// That process carries on by itself afterwards.
const RUN_LIMIT: Duration = Duration::from_secs(60);
/// The helper stays at least this long after running a command, for programs
/// that do their work on a thread and do not say so.
const LINGER: Duration = Duration::from_secs(15);

/// The top level of the menu. No real submenu has a null handle.
const TOP: ShellSub = ShellSub(0, 0);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    /// Load the menu of these files.
    Files(Vec<String>),
    /// Load the menu for the empty part of a folder.
    Background(String),
    /// Send what is in a submenu.
    Open(ShellSub),
    Run(u32),
    /// Run a command by its fixed name.
    Verb(String),
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text.as_bytes());
}

fn put_sub(out: &mut Vec<u8>, sub: ShellSub) {
    out.extend((sub.0 as i64).to_le_bytes());
    out.extend((sub.1 as u64).to_le_bytes());
}

/// Takes values off the front of a frame. `None` once it does not make sense.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }

    fn number(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }

    fn long(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }

    fn text(&mut self) -> Option<String> {
        let length = self.number()? as usize;
        String::from_utf8(self.bytes(length)?.to_vec()).ok()
    }

    fn sub(&mut self) -> Option<ShellSub> {
        Some(ShellSub(
            self.long()? as i64 as isize,
            self.long()? as usize,
        ))
    }
}

impl Request {
    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Request::Files(paths) => {
                out.push(b'f');
                paths.iter().for_each(|p| put_text(&mut out, p));
            }
            Request::Background(folder) => {
                out.push(b'b');
                put_text(&mut out, folder);
            }
            Request::Open(sub) => {
                out.push(b'o');
                put_sub(&mut out, *sub);
            }
            Request::Run(id) => {
                out.push(b'r');
                out.extend(id.to_le_bytes());
            }
            Request::Verb(verb) => {
                out.push(b'v');
                put_text(&mut out, verb);
            }
        }
        out
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        Some(match r.byte()? {
            b'f' => {
                let mut paths = Vec::new();
                while !r.0.is_empty() {
                    paths.push(r.text()?);
                }
                Request::Files(paths)
            }
            b'b' => Request::Background(r.text()?),
            b'o' => Request::Open(r.sub()?),
            b'r' => Request::Run(r.number()?),
            b'v' => Request::Verb(r.text()?),
            _ => return None,
        })
    }
}

/// Which submenu this is, then what is in it.
fn entries_to_bytes(sub: ShellSub, entries: &[ShellEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    put_sub(&mut out, sub);
    for entry in entries {
        let ShellEntry::Item {
            text,
            icon,
            enabled,
            ticked,
            then,
        } = entry
        else {
            out.push(b'-');
            continue;
        };
        out.push(b'i');
        put_text(&mut out, text);
        out.extend([u8::from(*enabled), u8::from(*ticked)]);
        match then {
            ShellThen::Run(id) => {
                out.push(b'r');
                out.extend(id.to_le_bytes());
            }
            ShellThen::Open(sub) => {
                out.push(b'o');
                put_sub(&mut out, *sub);
            }
        }
        let (width, height) = icon.as_ref().map_or((0, 0), |i| (i.width, i.height));
        out.extend(width.to_le_bytes());
        out.extend(height.to_le_bytes());
        if let Some(icon) = icon {
            out.extend(icon.pixels());
        }
    }
    out
}

fn entries_from_bytes(bytes: &[u8]) -> Option<(ShellSub, Vec<ShellEntry>)> {
    let mut r = Reader(bytes);
    let of = r.sub()?;
    let mut entries = Vec::new();
    while !r.0.is_empty() {
        if r.byte()? == b'-' {
            entries.push(ShellEntry::Line);
            continue;
        }
        let text = r.text()?;
        let (enabled, ticked) = (r.byte()? != 0, r.byte()? != 0);
        let then = match r.byte()? {
            b'r' => ShellThen::Run(r.number()?),
            _ => ShellThen::Open(r.sub()?),
        };
        let (width, height) = (r.number()?, r.number()?);
        let size = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let icon = Image::new(width, height, r.bytes(size)?.to_vec());
        entries.push(ShellEntry::Item {
            text,
            icon,
            enabled,
            ticked,
            then,
        });
    }
    Some((of, entries))
}

fn write_frame(to: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    to.write_all(&(bytes.len() as u32).to_le_bytes())?;
    to.write_all(bytes)?;
    to.flush()
}

fn read_frame(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MOST_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; length];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

enum Answer {
    Asked(Instant),
    Here(Vec<u8>),
}

/// The menu for some files or a folder, in a helper process. No call here
/// waits for another program.
pub struct HostedMenu {
    child: RefCell<Child>,
    requests: RefCell<ChildStdin>,
    replies: Receiver<Vec<u8>>,
    /// By the position of the submenu.
    answers: RefCell<HashMap<(isize, usize), Answer>>,
    /// The helper does not answer any more.
    broken: Cell<bool>,
    /// It has a command to finish, so it must outlive this.
    busy: Cell<bool>,
}

impl Drop for HostedMenu {
    fn drop(&mut self) {
        if !self.busy.get() {
            let child = self.child.get_mut();
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl HostedMenu {
    /// The menu of some files.
    pub fn new(paths: &[String]) -> Result<Self> {
        Self::start(&Request::Files(paths.to_vec()))
    }

    /// The menu for the empty part of a folder.
    pub fn background(folder: &str) -> Result<Self> {
        Self::start(&Request::Background(folder.to_string()))
    }

    fn start(first: &Request) -> Result<Self> {
        let exe = process::sibling(crate_common::names::FILES_EXE)?;
        let mut child = Command::new(exe)
            .arg(HOST_ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()?;
        let (Some(requests), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe).into());
        };
        let (sender, replies) = channel();
        std::thread::spawn(move || {
            while let Ok(frame) = read_frame(&mut output) {
                if sender.send(frame).is_err() {
                    break;
                }
            }
        });
        let menu = Self {
            child: RefCell::new(child),
            requests: RefCell::new(requests),
            replies,
            answers: RefCell::default(),
            broken: Cell::new(false),
            busy: Cell::new(false),
        };
        menu.send(first)?;
        // The helper sends the top level without being asked.
        let asked = Answer::Asked(Instant::now());
        menu.answers.borrow_mut().insert((TOP.0, TOP.1), asked);
        Ok(menu)
    }

    fn send(&self, request: &Request) -> Result<()> {
        let sent = write_frame(&mut *self.requests.borrow_mut(), &request.to_bytes());
        Ok(sent?)
    }

    /// What is in the menu, or in one of its submenus. `None` while it is not
    /// known yet, so ask again a little later.
    pub fn entries(&self, of: Option<ShellSub>) -> Option<Vec<ShellEntry>> {
        let of = of.unwrap_or(TOP);
        let key = (of.0, of.1);
        let mut answers = self.answers.borrow_mut();
        loop {
            match self.replies.try_recv() {
                Ok(bytes) => {
                    if let Some(sub) = Reader(&bytes).sub() {
                        answers.insert((sub.0, sub.1), Answer::Here(bytes));
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.broken.set(true);
                    break;
                }
            }
        }
        if let Some(Answer::Here(bytes)) = answers.get(&key) {
            let entries = entries_from_bytes(bytes).map(|(_, entries)| entries);
            return Some(entries.unwrap_or_else(no_answer));
        }
        if self.broken.get() {
            return Some(no_answer());
        }
        match answers.get(&key) {
            Some(Answer::Asked(when)) => {
                if when.elapsed() > PATIENCE {
                    self.broken.set(true);
                    return Some(no_answer());
                }
            }
            _ => {
                if self.send(&Request::Open(of)).is_err() {
                    self.broken.set(true);
                    return Some(no_answer());
                }
                answers.insert(key, Answer::Asked(Instant::now()));
            }
        }
        None
    }

    /// Run a command of the menu. It carries on after this returns.
    pub fn run(&self, id: u32) -> Result<()> {
        self.finish_with(&Request::Run(id))
    }

    /// Run a command by its fixed name, such as `eject`.
    pub fn run_named(&self, verb: &str) -> Result<()> {
        self.finish_with(&Request::Verb(verb.to_string()))
    }

    fn finish_with(&self, request: &Request) -> Result<()> {
        // What the command opens should come to the front. Only the program in
        // front may allow that, and it fails harmlessly.
        // SAFETY: takes a plain value.
        let _ = unsafe { AllowSetForegroundWindow(self.child.borrow().id()) };
        self.send(request)?;
        self.busy.set(true);
        Ok(())
    }
}

fn no_answer() -> Vec<ShellEntry> {
    vec![ShellEntry::Item {
        text: "Other programs did not answer".to_string(),
        icon: None,
        enabled: false,
        ticked: false,
        then: ShellThen::Run(0),
    }]
}

/// Ends calls to other processes that take too long, from a thread of its own.
/// Without it, one program that hangs would keep the whole menu from opening.
#[derive(Clone)]
struct Watchdog {
    started: Instant,
    /// When to act, in milliseconds since `started`, or 0 for never.
    due: Arc<AtomicU64>,
    /// The time between two calls that are ended, in milliseconds.
    limit: Arc<AtomicU64>,
}

impl Watchdog {
    /// Watch over the calls that this thread makes.
    fn new() -> Result<Self> {
        let dog = Self {
            started: Instant::now(),
            due: Arc::default(),
            limit: Arc::default(),
        };
        // SAFETY: takes a plain value, and COM is ready on this thread.
        let thread = unsafe {
            CoEnableCallCancellation(None)?;
            GetCurrentThreadId()
        };
        let own = dog.clone();
        std::thread::spawn(move || {
            let _com = Com::for_background();
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let due = own.due.load(Ordering::Acquire);
                if due == 0 || own.now() < due {
                    continue;
                }
                // SAFETY: takes plain values. Fails if no call is going on.
                let _ = unsafe { CoCancelCall(thread, 0) };
                let next = own.now() + own.limit.load(Ordering::Acquire);
                // Unless the work ended in the meantime.
                let _ = own
                    .due
                    .compare_exchange(due, next, Ordering::AcqRel, Ordering::Acquire);
            }
        });
        Ok(dog)
    }

    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn during<T>(&self, limit: Duration, work: impl FnOnce() -> T) -> T {
        let limit = limit.as_millis() as u64;
        self.limit.store(limit, Ordering::Release);
        self.due.store(self.now() + limit, Ordering::Release);
        let result = work();
        self.due.store(0, Ordering::Release);
        result
    }
}

const POST_REQUEST: usize = 1;
const TIMER_END: usize = 1;

struct Host {
    window: OnceCell<OwnedWindow>,
    menu: RefCell<Option<Rc<ShellMenu>>>,
    requests: Receiver<Option<Request>>,
    dog: Watchdog,
    /// A request is being handled. Other programs' code lets messages through
    /// while it runs, so more can arrive meanwhile.
    working: Cell<bool>,
    ran: Cell<Option<Instant>>,
    /// `NEEDED` before the command ran. Some programs start threads when the
    /// menu loads that never end, and those are nothing to wait for.
    idle: Cell<i32>,
    result: RefCell<Result<()>>,
}

/// How many threads of other programs' code hold on to this process, and one
/// for the reference that `host` keeps.
static NEEDED: AtomicI32 = AtomicI32::new(0);

impl Host {
    fn handle(&self, request: Request) -> Result<()> {
        let window = self.window.get().map_or(Window::none(), |w| **w);
        let menu = self.menu.borrow().clone();
        match (request, menu) {
            (Request::Files(paths), _) => {
                let load = || ShellMenu::new(&window, &paths);
                self.keep(self.dog.during(LOAD_LIMIT, load)?)
            }
            (Request::Background(folder), _) => {
                let load = || ShellMenu::background(&window, &folder);
                self.keep(self.dog.during(LOAD_LIMIT, load)?)
            }
            (Request::Open(sub), Some(menu)) => self.answer(&menu, sub),
            (Request::Run(id), Some(menu)) => {
                self.begin();
                self.dog.during(RUN_LIMIT, || menu.run(id))
            }
            (Request::Verb(verb), Some(menu)) => {
                self.begin();
                self.dog.during(RUN_LIMIT, || menu.run_named(&verb))
            }
            (_, None) => Ok(()),
        }
    }

    fn begin(&self) {
        self.ran.set(Some(Instant::now()));
        self.idle.set(NEEDED.load(Ordering::Acquire));
    }

    fn keep(&self, menu: ShellMenu) -> Result<()> {
        let menu = Rc::new(menu);
        *self.menu.borrow_mut() = Some(menu.clone());
        self.answer(&menu, TOP)
    }

    fn answer(&self, menu: &ShellMenu, sub: ShellSub) -> Result<()> {
        let of = Some(sub).filter(|s| s.0 != TOP.0);
        let entries = self.dog.during(LOAD_LIMIT, || menu.entries(of));
        let bytes = entries_to_bytes(sub, &entries);
        Ok(write_frame(&mut io::stdout().lock(), &bytes)?)
    }

    fn work(&self) {
        if self.working.replace(true) {
            return;
        }
        while let Ok(request) = self.requests.try_recv() {
            let Some(request) = request else {
                // Crate closed the menu.
                if self.ran.get().is_none() {
                    window::quit();
                }
                continue;
            };
            let result = self.handle(request);
            if result.is_err() {
                *self.result.borrow_mut() = result;
                if self.ran.get().is_none() {
                    window::quit();
                }
            }
            if self.ran.get().is_some() {
                if let Some(window) = self.window.get() {
                    window.start_timer(TIMER_END, 1_000, 500);
                }
            }
        }
        self.working.set(false);
    }

    fn is_needed(&self) -> bool {
        self.working.get()
            || self.ran.get().is_some_and(|r| r.elapsed() < LINGER)
            || NEEDED.load(Ordering::Acquire) > self.idle.get()
            || has_visible_window()
    }
}

/// Whether other programs' code has a window open in this process.
fn has_visible_window() -> bool {
    let mut last = None;
    // SAFETY: takes plain values and a live local. A window that closes
    // meanwhile ends the search early, and the next tick looks again.
    unsafe {
        while let Ok(window) = FindWindowExW(None, last, None, None) {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(window).as_bool() {
                return true;
            }
            last = Some(window);
        }
    }
    false
}

impl Handler for Rc<Host> {
    fn message(&self, _: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Posted(POST_REQUEST) => self.work(),
            Message::Timer(TIMER_END) => {
                if !self.is_needed() {
                    window::quit();
                }
            }
            _ => return None,
        }
        Some(0)
    }
}

fn listen(poster: Poster, to: std::sync::mpsc::Sender<Option<Request>>) {
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(frame) = read_frame(&mut input) {
            let Some(request) = Request::from_bytes(&frame) else {
                break;
            };
            let _ = to.send(Some(request));
            poster.post(POST_REQUEST);
        }
        let _ = to.send(None);
        poster.post(POST_REQUEST);
    });
}

/// Be the helper: load a menu, send it, run what is chosen, and end.
pub fn host() -> Result<()> {
    monitor::enable_per_monitor_dpi();
    let _com = Com::for_windows()?;
    let mut needed: Option<IUnknown> = None;
    // SAFETY: the counter is static, so it outlives every reference to it.
    unsafe {
        SHCreateThreadRef(NEEDED.as_ptr(), &mut needed)?;
        if let Some(needed) = &needed {
            SHSetThreadRef(needed)?;
            SHSetInstanceExplorer(needed);
        }
    }
    let (sender, requests) = channel();
    let host = Rc::new(Host {
        window: OnceCell::new(),
        menu: RefCell::default(),
        requests,
        dog: Watchdog::new()?,
        working: Cell::new(false),
        ran: Cell::new(None),
        idle: Cell::new(0),
        result: RefCell::new(Ok(())),
    });
    // Windows of other programs open near their owner, so it is at the mouse.
    let (x, y) = window::cursor();
    let area = Rect {
        left: x,
        top: y,
        right: x,
        bottom: y,
    };
    let window = window::create(HOST_CLASS, Kind::Hidden, area, false, Rc::new(host.clone()))?;
    let poster = window.poster();
    let _ = host.window.set(window);
    listen(poster, sender);
    window::run()?;
    // Files that a command put on the clipboard should outlive this process.
    // SAFETY: COM is ready on this thread. Does nothing for other owners.
    let _ = unsafe { OleFlushClipboard() };
    host.result.replace(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_survive_the_pipe() {
        let all = [
            Request::Files(vec![r"C:\a b\ü.txt".into(), r"D:\".into()]),
            Request::Background(r"C:\x".into()),
            Request::Open(ShellSub(-5, 3)),
            Request::Run(77),
            Request::Verb("eject".into()),
        ];
        let mut pipe = Vec::new();
        for r in &all {
            write_frame(&mut pipe, &r.to_bytes()).unwrap();
        }
        let mut pipe = &pipe[..];
        for r in all {
            let frame = read_frame(&mut pipe).unwrap();
            assert_eq!(Request::from_bytes(&frame), Some(r));
        }
        assert!(read_frame(&mut pipe).is_err());
    }

    #[test]
    fn entries_survive_the_pipe_and_broken_ones_do_not() {
        let entries = [
            ShellEntry::Item {
                text: "Öffnen".into(),
                icon: Image::new(1, 2, vec![1, 2, 3, 4, 5, 6, 7, 8]),
                enabled: true,
                ticked: false,
                then: ShellThen::Run(9),
            },
            ShellEntry::Line,
            ShellEntry::Item {
                text: "Send to".into(),
                icon: None,
                enabled: false,
                ticked: true,
                then: ShellThen::Open(ShellSub(12, 4)),
            },
        ];
        let bytes = entries_to_bytes(ShellSub(1, 2), &entries);
        let (of, back) = entries_from_bytes(&bytes).unwrap();
        assert_eq!(of, ShellSub(1, 2));
        let shape = |entries: &[ShellEntry]| -> Vec<String> {
            entries
                .iter()
                .map(|e| match e {
                    ShellEntry::Line => "line".to_string(),
                    ShellEntry::Item {
                        text,
                        icon,
                        enabled,
                        ticked,
                        then,
                    } => {
                        let icon = icon
                            .as_ref()
                            .map(|i| (i.width, i.height, i.pixels().to_vec()));
                        format!("{text} {icon:?} {enabled} {ticked} {then:?}")
                    }
                })
                .collect()
        };
        assert_eq!(shape(&back), shape(&entries));
        assert!(entries_from_bytes(&bytes[..bytes.len() - 1]).is_none());
    }

    #[test]
    fn a_frame_that_is_too_long_is_refused() {
        assert!(read_frame(&mut &[0xff, 0xff, 0xff, 0xff, 1][..]).is_err());
    }
}
