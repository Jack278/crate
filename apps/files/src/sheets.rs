//! The small windows: questions, bulk rename, selecting by filter and rules.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use crate_common::files::date;
use crate_common::files::entry::Entry;
use crate_common::files::filter::{Context, Filter};
use crate_common::files::rename::{plan, steps, Letters, Recipe, Renamed, Source};
use crate_common::files::rules::{Rule, Tidy};
use crate_ui::form::{self, Host, Page, Sheet};
use crate_ui::Widget;
use crate_win::draw::{glyph, Font};
use crate_win::files::Operation;
use crate_win::folders;
use crate_win::window::Window;

use crate::app::{After, App};
use crate::frame::{tidy_moves, Frame};
use crate::workers::Work;

fn open<S: Sheet>(app: &Rc<App>, owner: &Window, sheet: S) {
    let opened = form::open(&app.factory, app.theme.get(), owner, sheet);
    if let Err(e) = opened {
        app.log.write(&format!("no form: {e}"));
    }
}

// ---- Yes or no ----

struct Ask {
    app: Rc<App>,
    title: &'static str,
    text: String,
    yes: &'static str,
    work: Work,
}

#[derive(Clone)]
enum Answer {
    Yes,
    No,
}

impl Sheet for Ask {
    type Action = Answer;

    fn title(&self) -> String {
        self.title.into()
    }

    fn size(&self) -> (i32, i32) {
        (420, 176)
    }

    fn build(&self, _: &[String], page: &mut Page<Answer>) {
        page.text((22, 18, 376, 26), self.title, Font::Strong, false);
        let text = Widget::Paragraph(self.text.clone());
        page.place((22, 48, 376, 64), text, None);
        page.button((200, 124, 92, 34), "Cancel", false, Some(Answer::No));
        page.button((300, 124, 98, 34), self.yes, true, Some(Answer::Yes));
    }

    fn act(&self, action: Answer, host: &dyn Host) {
        host.close();
        if let Answer::Yes = action {
            self.app.work(self.work.clone(), After::default());
        }
    }

    fn enter(&self) -> Option<Answer> {
        Some(Answer::Yes)
    }

    fn closed(&self) {
        self.app.quit_if_idle();
    }
}

pub fn ask_to_delete(app: &Rc<App>, owner: &Window, files: Vec<String>, erase: bool) {
    let what = match &files[..] {
        [one] => format!("“{}”", crate_common::files::place::leaf(one)),
        many => format!("these {} items", many.len()),
    };
    let sheet = if erase {
        Ask {
            app: app.clone(),
            title: "Delete for good?",
            text: format!("This deletes {what} without a way to get it back."),
            yes: "Delete",
            work: Work::Files(Operation::Erase { files }),
        }
    } else {
        Ask {
            app: app.clone(),
            title: "Move to the Recycle Bin?",
            text: format!("This moves {what} to the Recycle Bin."),
            yes: "Delete",
            work: Work::Files(Operation::Delete { files }),
        }
    };
    open(app, owner, sheet);
}

pub fn ask_to_empty_bin(app: &Rc<App>, owner: &Window) {
    let sheet = Ask {
        app: app.clone(),
        title: "Empty the Recycle Bin?",
        text: "This deletes everything in the Recycle Bin for good.".into(),
        yes: "Empty",
        work: Work::EmptyBin,
    };
    open(app, owner, sheet);
}

// ---- One line of text ----

struct RenameTag {
    app: Rc<App>,
    tag: usize,
}

impl Sheet for RenameTag {
    type Action = Answer;

    fn title(&self) -> String {
        "Rename tag".into()
    }

    fn size(&self) -> (i32, i32) {
        (380, 148)
    }

    fn fields(&self) -> Vec<String> {
        vec![self.app.tags.borrow().name(self.tag).to_string()]
    }

    fn build(&self, _: &[String], page: &mut Page<Answer>) {
        page.text((22, 16, 336, 24), "Name of this tag", Font::Strong, false);
        page.field((22, 46, 336, 34), 0, "Leave empty for the colour");
        page.button((170, 96, 88, 34), "Cancel", false, Some(Answer::No));
        page.button((266, 96, 92, 34), "Rename", true, Some(Answer::Yes));
    }

    fn act(&self, action: Answer, host: &dyn Host) {
        if let Answer::Yes = action {
            // Tabs separate the fields of the file that tags are saved in.
            let name = host.text(0).replace('\t', " ");
            self.app.tags.borrow_mut().rename(self.tag, &name);
            self.app.save_tags();
            self.app.each(|f| f.tags_changed());
        }
        host.close();
    }

    fn enter(&self) -> Option<Answer> {
        Some(Answer::Yes)
    }

    fn closed(&self) {
        self.app.quit_if_idle();
    }
}

pub fn rename_tag(app: &Rc<App>, owner: &Window, tag: usize) {
    let sheet = RenameTag {
        app: app.clone(),
        tag,
    };
    open(app, owner, sheet);
}

// ---- Selecting by filter ----

struct SelectBy {
    frame: Rc<Frame>,
    entries: Vec<(Entry, Option<String>)>,
}

#[derive(Clone)]
enum Pick {
    Select { add: bool },
    Example(&'static str),
}

const EXAMPLES: [(&str, &str); 6] = [
    ("ext:pdf,docx", "These endings"),
    ("kind:image", "All pictures"),
    ("size:>100mb", "Large files"),
    ("date:<7d", "Changed this week"),
    ("date:>1y", "Older than a year"),
    ("tag:red", "With a tag"),
];

impl SelectBy {
    fn count(&self, text: &str) -> usize {
        let filter = Filter::parse(text);
        if filter.is_empty() || !filter.unknown.is_empty() {
            return 0;
        }
        let now = folders::now();
        let matches = |(e, tag): &&(Entry, Option<String>)| {
            let tag = tag.as_deref();
            filter.matches(e, &Context { now, tag })
        };
        self.entries.iter().filter(matches).count()
    }
}

impl Sheet for SelectBy {
    type Action = Pick;

    fn title(&self) -> String {
        "Select files".into()
    }

    fn size(&self) -> (i32, i32) {
        (520, 318)
    }

    fn fields(&self) -> Vec<String> {
        vec![String::new()]
    }

    fn build(&self, texts: &[String], page: &mut Page<Pick>) {
        page.text(
            (22, 16, 476, 24),
            "Select files that match",
            Font::Strong,
            false,
        );
        page.field(
            (22, 46, 476, 34),
            0,
            "Part of a name, or one of the examples",
        );
        let filter = Filter::parse(&texts[0]);
        let count = self.count(&texts[0]);
        let note = match filter.unknown.first() {
            Some(part) => format!("“{part}” is not something to select by"),
            None if filter.is_empty() => "Put several together to narrow it down".into(),
            None if count == 1 => "1 file matches".into(),
            None => format!("{count} files match"),
        };
        page.text((22, 84, 476, 22), note, Font::Small, true);
        for (i, (text, what)) in EXAMPLES.iter().enumerate() {
            let (column, row) = (i as i32 % 2, i as i32 / 2);
            let at = (22 + 242 * column, 116 + 46 * row, 234, 42);
            page.place(at, Widget::Card, Some(Pick::Example(text)));
            page.text((at.0 + 12, at.1 + 3, 210, 20), *what, Font::Normal, false);
            page.text((at.0 + 12, at.1 + 21, 210, 18), *text, Font::Small, true);
        }
        let can = count > 0;
        let add = can.then_some(Pick::Select { add: true });
        page.button((202, 268, 170, 34), "Add to selection", false, add);
        let select = can.then_some(Pick::Select { add: false });
        page.button((380, 268, 118, 34), "Select", can, select);
    }

    fn act(&self, action: Pick, host: &dyn Host) {
        match action {
            Pick::Example(text) => {
                let now = host.text(0);
                let joined = match now.trim() {
                    "" => text.to_string(),
                    now => format!("{now} {text}"),
                };
                host.set_text(0, &joined);
                host.refresh();
            }
            Pick::Select { add } => {
                let text = host.text(0);
                if self.count(&text) == 0 {
                    return;
                }
                let filter = Filter::parse(&text);
                let app = self.frame.app.clone();
                let folder = self.frame.folder().unwrap_or_default();
                self.frame.select(|p| {
                    let tags = app.tags.borrow();
                    let now = folders::now();
                    p.select_where(add, |e| {
                        let tag = tags.of(&e.path_in(&folder)).map(|t| tags.name(t));
                        filter.matches(e, &Context { now, tag })
                    });
                });
                host.close();
            }
        }
    }

    fn enter(&self) -> Option<Pick> {
        Some(Pick::Select { add: false })
    }

    fn closed(&self) {
        self.frame.app.quit_if_idle();
    }
}

pub fn select_by(frame: &Rc<Frame>) {
    let entries = {
        let state = frame.state.borrow();
        let tags = frame.app.tags.borrow();
        let Some(pane) = state.pane() else { return };
        let all = (0..pane.shown.len()).filter_map(|at| pane.entry(at));
        all.map(|e| {
            let tag = tags.of(&pane.path(e)).map(|t| tags.name(t).to_string());
            (e.clone(), tag)
        })
        .collect()
    };
    let sheet = SelectBy {
        frame: frame.clone(),
        entries,
    };
    open(&frame.app, &frame.window(), sheet);
}

// ---- Renaming many files ----

struct RenameMany {
    frame: Rc<Frame>,
    paths: Vec<String>,
    sources: Vec<Source>,
    /// The other names in the folder.
    others: Vec<String>,
    letters: Cell<Letters>,
    match_case: Cell<bool>,
    endings: Cell<bool>,
    first: Cell<i32>,
}

#[derive(Clone)]
enum Change {
    Letters(Letters),
    MatchCase,
    Endings,
    Insert(&'static str),
    Rename,
    Cancel,
}

const ROWS: i32 = 9;

impl RenameMany {
    fn recipe(&self, texts: &[String]) -> Recipe {
        let pattern = texts[2].trim();
        Recipe {
            find: texts[0].clone(),
            replace: texts[1].clone(),
            pattern: if pattern.is_empty() {
                "{name}".into()
            } else {
                pattern.into()
            },
            start: texts[3].trim().parse().unwrap_or(1),
            letters: self.letters.get(),
            match_case: self.match_case.get(),
            endings: self.endings.get(),
        }
    }

    fn plan(&self, texts: &[String]) -> Vec<Renamed> {
        plan(&self.sources, &self.others, &self.recipe(texts))
    }
}

impl Sheet for RenameMany {
    type Action = Change;

    fn title(&self) -> String {
        format!("Rename {} items", self.sources.len())
    }

    fn size(&self) -> (i32, i32) {
        (760, 560)
    }

    fn fields(&self) -> Vec<String> {
        vec![String::new(), String::new(), "{name}".into(), "1".into()]
    }

    fn build(&self, texts: &[String], page: &mut Page<Change>) {
        page.text((22, 14, 340, 22), "Find", Font::Small, true);
        page.field((22, 36, 350, 34), 0, "Text in the names");
        page.text((388, 14, 340, 22), "Replace with", Font::Small, true);
        page.field((388, 36, 350, 34), 1, "Nothing");
        page.text((22, 78, 340, 22), "New name", Font::Small, true);
        page.field((22, 100, 350, 34), 2, "{name}");
        page.text((388, 78, 120, 22), "Count from", Font::Small, true);
        page.field((388, 100, 90, 34), 3, "1");
        let parts = [
            ("Name", "{name}"),
            ("Number", "{n}"),
            ("001", "{n:3}"),
            ("Date", "{date}"),
        ];
        for (i, (name, part)) in parts.into_iter().enumerate() {
            let at = (490 + 63 * i as i32, 100, 59, 34);
            page.button(at, name, false, Some(Change::Insert(part)));
        }
        let kinds = [
            ("As it is", Letters::Keep),
            ("lower", Letters::Lower),
            ("UPPER", Letters::Upper),
            ("Title", Letters::Title),
        ];
        for (i, (text, letters)) in kinds.into_iter().enumerate() {
            let choice = Widget::Choice {
                text: text.into(),
                on: self.letters.get() == letters,
            };
            let at = (22 + 88 * i as i32, 148, 84, 32);
            page.place(at, choice, Some(Change::Letters(letters)));
        }
        for (left, text, on, action) in [
            (388, "Match case", self.match_case.get(), Change::MatchCase),
            (546, "Endings too", self.endings.get(), Change::Endings),
        ] {
            page.place((left, 152, 44, 24), Widget::Switch(on), Some(action));
            page.text((left + 54, 152, 100, 24), text, Font::Normal, false);
        }
        let renamed = self.plan(texts);
        let count = renamed.len() as i32;
        let first = self.first.get().clamp(0, (count - ROWS).max(0));
        self.first.set(first);
        page.place((22, 194, 716, 34 + 30 * ROWS), Widget::Box, None);
        page.text((38, 198, 330, 26), "Now", Font::Small, true);
        page.text((394, 198, 330, 26), "Then", Font::Small, true);
        let rows = self.sources.iter().zip(&renamed);
        for (i, (s, r)) in rows.enumerate().skip(first as usize).take(ROWS as usize) {
            let top = 224 + 30 * (i as i32 - first);
            page.text((38, top, 330, 28), &*s.name, Font::Normal, true);
            page.text((370, top, 20, 28), glyph::NEXT, Font::SmallIcon, true);
            let same = r.name == s.name;
            page.text((394, top, 240, 28), &*r.name, Font::Normal, same);
            if let Some(problem) = r.problem.filter(|_| !same) {
                page.text((610, top, 122, 28), problem, Font::Small, true);
            }
        }
        let problems = renamed
            .iter()
            .zip(&self.sources)
            .filter(|(r, s)| r.problem.is_some() && r.name != s.name)
            .count();
        let changed = renamed
            .iter()
            .zip(&self.sources)
            .filter(|(r, s)| r.name != s.name);
        let changed = changed.count();
        let note = match problems {
            0 if changed == 0 => "No name changes yet".to_string(),
            0 => format!("{changed} names change"),
            1 => "One name cannot be used".to_string(),
            n => format!("{n} names cannot be used"),
        };
        page.text((22, 512, 380, 34), note, Font::Normal, true);
        page.button((530, 512, 98, 34), "Cancel", false, Some(Change::Cancel));
        let can = problems == 0 && changed > 0;
        page.button(
            (636, 512, 102, 34),
            "Rename",
            can,
            can.then_some(Change::Rename),
        );
    }

    fn act(&self, action: Change, host: &dyn Host) {
        match action {
            Change::Letters(letters) => self.letters.set(letters),
            Change::MatchCase => self.match_case.set(!self.match_case.get()),
            Change::Endings => self.endings.set(!self.endings.get()),
            Change::Insert(part) => {
                let text = host.text(2);
                host.set_text(2, &format!("{text}{part}"));
            }
            Change::Cancel => return host.close(),
            Change::Rename => {
                let texts: Vec<String> = (0..4).map(|i| host.text(i)).collect();
                let renamed = self.plan(&texts);
                let changes = renamed.iter().zip(&self.sources);
                let bad = |(r, s): (&Renamed, &Source)| r.problem.is_some() && r.name != s.name;
                if changes.clone().any(bad) {
                    return;
                }
                let folder = |path: &str| crate_common::files::place::parent(path);
                let pairs: Vec<(String, String)> = self
                    .paths
                    .iter()
                    .zip(&renamed)
                    .filter_map(|(path, r)| {
                        let to = crate_common::files::entry::join(&folder(path)?, &r.name);
                        Some((path.clone(), to))
                    })
                    .collect();
                let steps = steps(&pairs);
                if !steps.is_empty() {
                    let pane = self.frame.state.borrow().pane().map(|p| p.id);
                    let after = After {
                        pane,
                        select: true,
                        ..After::default()
                    };
                    let work = Work::Files(Operation::Put(steps));
                    self.frame.app.work(work, after);
                }
                return host.close();
            }
        }
        host.refresh();
    }

    fn enter(&self) -> Option<Change> {
        Some(Change::Rename)
    }

    fn wheel(&self, rows: i32) {
        self.first.set(self.first.get() - rows);
    }

    fn closed(&self) {
        self.frame.app.quit_if_idle();
    }
}

pub fn rename_many(frame: &Rc<Frame>) {
    let sheet = {
        let state = frame.state.borrow();
        let Some(pane) = state.pane() else { return };
        let selected = pane.selected();
        let names: HashSet<&str> = selected.iter().map(|e| e.name.as_str()).collect();
        let others = pane.entries.iter().map(|e| e.name.clone());
        RenameMany {
            frame: frame.clone(),
            paths: pane.selected_paths(),
            others: others.filter(|n| !names.contains(n.as_str())).collect(),
            sources: selected
                .iter()
                .map(|e| Source {
                    name: e.name.clone(),
                    folder: e.is_folder(),
                    date: date::iso(e.modified),
                })
                .collect(),
            letters: Cell::new(Letters::Keep),
            match_case: Cell::new(false),
            endings: Cell::new(false),
            first: Cell::new(0),
        }
    };
    open(&frame.app, &frame.window(), sheet);
}

// ---- Rules that sort files into folders ----

struct Rules {
    frame: Rc<Frame>,
    entries: Vec<Entry>,
    folder: String,
    automatic: Cell<bool>,
    count: Cell<usize>,
    first: Cell<i32>,
    start: RefCell<Tidy>,
}

#[derive(Clone)]
enum Edit {
    Automatic,
    Add,
    Remove(usize),
    Save,
    Now,
}

const MOST_RULES: usize = 40;
const RULE_ROWS: i32 = 7;

impl Rules {
    /// The rules as typed so far. Empty lines are no rules.
    fn tidy(&self, texts: &[String]) -> Tidy {
        let rules = texts.chunks_exact(2).map(|pair| Rule {
            matching: pair[0].trim().replace('\t', " "),
            into: pair[1].trim().replace('\t', " "),
        });
        let empty = |r: &Rule| r.matching.is_empty() && r.into.is_empty();
        Tidy {
            folder: self.folder.clone(),
            automatic: self.automatic.get(),
            rules: rules.filter(|r| !empty(r)).collect(),
        }
    }

    fn texts(&self, host: &dyn Host) -> Vec<String> {
        (0..self.count.get() * 2).map(|i| host.text(i)).collect()
    }

    fn save(&self, tidy: &Tidy) {
        let app = &self.frame.app;
        {
            let mut all = app.tidies.borrow_mut();
            all.retain(|t| !t.folder.eq_ignore_ascii_case(&self.folder));
            if !tidy.rules.is_empty() {
                all.push(tidy.clone());
            }
        }
        app.save_rules();
    }
}

impl Sheet for Rules {
    type Action = Edit;

    fn title(&self) -> String {
        "Sort files by rules".into()
    }

    fn size(&self) -> (i32, i32) {
        (640, 490)
    }

    fn fields(&self) -> Vec<String> {
        let start = self.start.borrow();
        let rules = start.rules.iter();
        rules
            .flat_map(|r| [r.matching.clone(), r.into.clone()])
            .collect()
    }

    fn build(&self, texts: &[String], page: &mut Page<Edit>) {
        let name = crate_common::files::place::leaf(&self.folder);
        page.text(
            (22, 14, 596, 24),
            format!("Rules for {name}"),
            Font::Strong,
            false,
        );
        let how = "The first rule that fits a file moves it. Folders stay where they are";
        page.text((22, 38, 596, 20), how, Font::Small, true);
        page.text((22, 66, 300, 20), "Files that match", Font::Small, true);
        page.text((330, 66, 240, 20), "go into this folder", Font::Small, true);
        let count = self.count.get();
        let most = (count as i32 - RULE_ROWS).max(0);
        let first = self.first.get().clamp(0, most);
        self.first.set(first);
        let all = self.tidy(texts);
        for i in (first as usize..count).take(RULE_ROWS as usize) {
            let top = 88 + 42 * (i as i32 - first);
            page.field((22, top, 300, 34), i * 2, "kind:image or ext:pdf");
            page.field((330, top, 244, 34), i * 2 + 1, "Folder name");
            let remove = Widget::Symbol(glyph::CLOSE);
            page.place((582, top, 36, 34), remove, Some(Edit::Remove(i)));
        }
        let bottom = 88 + 42 * RULE_ROWS;
        if count < MOST_RULES {
            page.button((22, bottom, 120, 32), "Add a rule", false, Some(Edit::Add));
        }
        let auto = Widget::Switch(self.automatic.get());
        page.place((330, bottom + 4, 44, 24), auto, Some(Edit::Automatic));
        let text = "Whenever I open this folder";
        page.text((384, bottom + 4, 234, 24), text, Font::Normal, false);
        let bad = all.rules.iter().find_map(Rule::problem);
        let moves = all.plan(&self.entries, folders::now()).len();
        let note = match (bad, moves) {
            (Some(problem), _) => problem.to_string(),
            (None, 0) => "No file here matches right now".into(),
            (None, 1) => "1 file would move now".into(),
            (None, n) => format!("{n} files would move now"),
        };
        page.text((22, 438, 300, 34), note, Font::Normal, true);
        let ok = bad.is_none();
        let now = (ok && moves > 0).then_some(Edit::Now);
        page.button((384, 438, 126, 34), "Sort now", false, now);
        page.button((518, 438, 100, 34), "Save", ok, ok.then_some(Edit::Save));
    }

    fn act(&self, action: Edit, host: &dyn Host) {
        match action {
            Edit::Automatic => self.automatic.set(!self.automatic.get()),
            Edit::Add => {
                let count = self.count.get();
                self.count.set(count + 1);
                host.set_text(count * 2 + 1, "");
                self.first.set(i32::MAX);
            }
            Edit::Remove(rule) => {
                let mut texts = self.texts(host);
                texts.drain(rule * 2..rule * 2 + 2);
                texts.extend([String::new(), String::new()]);
                for (i, text) in texts.iter().enumerate() {
                    host.set_text(i, text);
                }
                self.count.set(self.count.get() - 1);
            }
            Edit::Save | Edit::Now => {
                let tidy = self.tidy(&self.texts(host));
                if tidy.rules.iter().any(|r| r.problem().is_some()) {
                    return;
                }
                self.save(&tidy);
                if matches!(action, Edit::Now) {
                    let moves = tidy_moves(&tidy, &self.entries);
                    if !moves.is_empty() {
                        let work = Work::Files(Operation::Put(moves));
                        self.frame.app.work(work, After::default());
                    }
                }
                return host.close();
            }
        }
        host.refresh();
    }

    fn enter(&self) -> Option<Edit> {
        Some(Edit::Save)
    }

    fn wheel(&self, rows: i32) {
        self.first
            .set(self.first.get().saturating_sub(rows.signum()));
    }

    fn closed(&self) {
        self.frame.app.quit_if_idle();
    }
}

pub fn tidy(frame: &Rc<Frame>, folder: String) {
    let entries = {
        let state = frame.state.borrow();
        state.pane().map(|p| p.entries.clone()).unwrap_or_default()
    };
    let known = {
        let all = frame.app.tidies.borrow();
        all.iter()
            .find(|t| t.folder.eq_ignore_ascii_case(&folder))
            .cloned()
    };
    let start = known.unwrap_or_else(|| Tidy::suggested(&folder));
    let sheet = Rules {
        frame: frame.clone(),
        entries,
        automatic: Cell::new(start.automatic),
        count: Cell::new(start.rules.len()),
        first: Cell::new(0),
        folder,
        start: RefCell::new(start),
    };
    open(&frame.app, &frame.window(), sheet);
}
