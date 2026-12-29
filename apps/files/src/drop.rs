//! Files that are dragged onto the window.

use std::rc::{Rc, Weak};

use crate_common::files::place::{is_within, parent, Place};
use crate_win::dragdrop::{DropTarget, Effect};
use crate_win::files::Operation;

use crate::app::After;
use crate::chrome::Hit;
use crate::frame::{Frame, TIMER_SPRING};
use crate::workers::Work;

pub struct Target(pub Weak<Frame>);

/// How long files rest on a tab or folder before it opens.
const SPRING_MS: u32 = 700;

enum Goal {
    Folder(String),
    Bin,
    Tag(usize),
    /// Pin folders to the side bar.
    Pins,
}

impl Frame {
    fn goal(&self, hit: &Hit) -> Option<Goal> {
        let state = self.state.borrow();
        let of = |place: &Place| match place {
            Place::Folder(_) => place.folder().map(|p| Goal::Folder(p.into())),
            Place::RecycleBin => Some(Goal::Bin),
            Place::Tag(tag) => Some(Goal::Tag(*tag)),
            _ => None,
        };
        match hit {
            Hit::Tab(tab) | Hit::TabClose(tab) => {
                let tab = state.tabs.get(*tab)?;
                of(&tab.panes.get(tab.active)?.place)
            }
            Hit::Crumb(place) => of(place),
            Hit::Side(row) | Hit::SideArrow(row) => {
                of(state.side_rows.get(*row)?.place.as_ref()?)
            }
            Hit::SideBlank => Some(Goal::Pins),
            Hit::Item(pane, at) | Hit::Check(pane, at) => {
                let pane = state.panes().get(*pane)?;
                match pane.entry(*at) {
                    Some(e)
                        if e.is_folder()
                            && pane.place != Place::RecycleBin
                            && e.network_kind() != Some("Computer") =>
                    {
                        Some(Goal::Folder(pane.path(e)))
                    }
                    _ => of(&pane.place),
                }
            }
            Hit::Blank(pane) | Hit::Strip(pane) | Hit::Bar(pane) => {
                of(&state.panes().get(*pane)?.place)
            }
            _ => None,
        }
    }

    /// What a drag has rested on opens, so that files can go further inside.
    pub fn spring(self: &Rc<Self>) {
        let hit = self.state.borrow().drop_at.clone();
        match hit {
            Some(Hit::Tab(tab) | Hit::TabClose(tab)) => self.show_tab(tab),
            Some(Hit::SideArrow(row) | Hit::Side(row)) => {
                let closed = {
                    let state = self.state.borrow();
                    state
                        .side_rows
                        .get(row)
                        .is_some_and(|r| r.branches == Some(false))
                };
                if closed {
                    self.unfold(row);
                }
            }
            Some(Hit::Item(pane, at)) => {
                let folder = {
                    let state = self.state.borrow();
                    let pane = state.panes().get(pane);
                    pane.and_then(|p| Some(p.path(p.entry(at).filter(|e| e.is_folder())?)))
                };
                if let Some(folder) = folder {
                    self.activate(pane);
                    self.go(Place::Folder(folder));
                }
            }
            _ => {}
        }
    }
}

/// Moving a file to where it is, or a folder into itself, makes no sense.
fn pointless(file: &str, to: &str) -> bool {
    parent(file).is_some_and(|p| p.eq_ignore_ascii_case(to)) || is_within(to, file)
}

impl DropTarget for Target {
    fn over(&self, x: i32, y: i32, files: &[String], forced: Option<Effect>) -> Effect {
        let Some(frame) = self.0.upgrade() else {
            return Effect::None;
        };
        let hit = frame.hit(x, y);
        let goal = hit.as_ref().and_then(|h| frame.goal(h));
        let effect = match &goal {
            None => Effect::None,
            Some(Goal::Bin) => Effect::Move,
            Some(Goal::Tag(_) | Goal::Pins) => Effect::Open,
            Some(Goal::Folder(to)) => {
                let useless = files.iter().all(|f| pointless(f, to));
                let same_drive = files
                    .iter()
                    .all(|f| f.get(..2).is_some_and(|d| to.get(..2) == Some(d)));
                match forced {
                    Some(Effect::Copy) => Effect::Copy,
                    _ if useless => Effect::None,
                    Some(effect) => effect,
                    None if same_drive => Effect::Move,
                    None => Effect::Copy,
                }
            }
        };
        // Tabs open even if their folder is no place for these files.
        let springs = matches!(hit, Some(Hit::Tab(_) | Hit::TabClose(_)));
        let shown = hit.filter(|_| effect != Effect::None || springs);
        let changed = {
            let mut state = frame.state.borrow_mut();
            let changed = state.drop_at != shown;
            state.drop_at = shown;
            changed
        };
        if changed {
            frame.window().start_timer(TIMER_SPRING, SPRING_MS, 50);
            frame.redraw();
        }
        effect
    }

    fn left(&self) {
        if let Some(frame) = self.0.upgrade() {
            frame.window().stop_timer(TIMER_SPRING);
            frame.state.borrow_mut().drop_at = None;
            frame.redraw();
        }
    }

    fn dropped(&self, x: i32, y: i32, files: Vec<String>, effect: Effect) {
        let Some(frame) = self.0.upgrade() else {
            return;
        };
        let goal = frame.hit(x, y).and_then(|h| frame.goal(&h));
        let app = frame.app.clone();
        match goal {
            Some(Goal::Folder(to)) => {
                let here = frame.folder().as_deref() == Some(&to);
                let after = After {
                    pane: frame.state.borrow().pane().filter(|_| here).map(|p| p.id),
                    select: here,
                    ..After::default()
                };
                let operation = if effect == Effect::Move {
                    let files: Vec<String> =
                        files.into_iter().filter(|f| !pointless(f, &to)).collect();
                    if files.is_empty() {
                        return;
                    }
                    Operation::Move { files, to }
                } else {
                    Operation::Copy { files, to }
                };
                app.work(Work::Files(operation), after);
            }
            Some(Goal::Bin) => {
                app.work(Work::Files(Operation::Delete { files }), After::default());
            }
            Some(Goal::Tag(tag)) => {
                {
                    let mut tags = app.tags.borrow_mut();
                    files.iter().for_each(|f| tags.set(f, Some(tag)));
                }
                app.save_tags();
                app.each(|f| f.tags_changed());
            }
            Some(Goal::Pins) => {
                let mut pins = app.pins.borrow().clone();
                for file in files {
                    let known = pins.iter().any(|p| p.eq_ignore_ascii_case(&file));
                    if !known && std::path::Path::new(&file).is_dir() {
                        pins.push(file);
                    }
                }
                app.set_pins(pins);
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_cannot_go_into_itself() {
        assert!(pointless(r"C:\a", r"C:\a\b"));
        assert!(pointless(r"C:\a", r"C:\a"));
        assert!(pointless(r"C:\a\x.txt", r"c:\A"));
        assert!(!pointless(r"C:\a\x.txt", r"C:\b"));
        assert!(!pointless(r"C:\a", r"C:\ab"));
    }
}
