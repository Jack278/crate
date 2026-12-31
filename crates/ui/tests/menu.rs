//! Opens real menus over every kind of window that has them, and clicks in
//! them the way Windows delivers a click.
//!
//! These take the focus for a few seconds, so they do not run by default:
//!
//! ```text
//! cargo test -p crate-ui --test menu -- --ignored --test-threads=1
//! ```

#![cfg(windows)]

use std::rc::Rc;
use std::time::Duration;

use crate_common::layout::Rect;
use crate_common::settings::Settings;
use crate_ui::menu::{self, At, Entry, Item, MENU_CLASS, WHERE_MESSAGE};
use crate_win::draw::Factory;
use crate_win::driver::{ask, click, is_above, title, wait_for, windows};
use crate_win::theme::Theme;
use crate_win::window::{self, registered_message, Handler, Kind, Message, Window};

const SOON: Duration = Duration::from_secs(5);
const OWNER_CLASS: &str = "Crate.MenuTest";

struct Quiet;

impl Handler for Quiet {
    fn message(&self, _: &Window, _: Message<'_>) -> Option<isize> {
        None
    }
}

/// Show a menu over a window of this kind while `user` does something to it on
/// another thread. Returns what was chosen, and what `user` found out.
fn with_menu<T: Send + 'static>(
    kind: Kind,
    user: impl FnOnce(Window, Window) -> T + Send + 'static,
) -> (Option<&'static str>, T) {
    let area = Rect {
        left: 200,
        top: 200,
        right: 700,
        bottom: 500,
    };
    let owner = window::create(OWNER_CLASS, kind, area, false, Rc::new(Quiet)).unwrap();
    owner.show_at_its_place();
    let user = std::thread::spawn(move || {
        let find = |class: &str| windows(std::process::id(), class).first().copied();
        let owner = find(OWNER_CLASS).expect("the owner is not visible");
        let menu = wait_for(SOON, || find(MENU_CLASS)).expect("no menu opened");
        std::thread::sleep(Duration::from_millis(200));
        let found = user(owner, menu);
        // Whatever happened, let the menu close.
        if wait_for(Duration::from_secs(1), || {
            find(MENU_CLASS).is_none().then_some(())
        })
        .is_none()
        {
            crate_win::driver::key(&owner, 0x1B);
        }
        found
    });
    let rows: Vec<Entry<&'static str>> = vec![
        Entry::Strip(vec![Item::new("Cut", "cut"), Item::new("Copy", "copy")]),
        Entry::Line,
        Item::new("Open", "open").into(),
        Item::new("Never", "never").enabled(false).into(),
    ];
    let theme = Theme::of(&Settings::default());
    // On top of its owner, as when somebody right-clicks inside a window.
    let chosen = menu::show(
        &Factory::new().unwrap(),
        theme,
        &owner,
        At::Point(300, 300),
        rows,
    );
    (chosen, user.join().unwrap())
}

fn click_item(menu: &Window, at: usize, right: bool) {
    let spot = ask(menu, registered_message(WHERE_MESSAGE), at, 0).unwrap();
    click(menu, (spot & 0xffff) as i32, (spot >> 16) as i32, right);
}

/// Everything in Crate that opens menus: the taskbar, Start, the file manager
/// and the desktop.
const OWNERS: [Kind; 4] = [Kind::Bar, Kind::Panel, Kind::Frame, Kind::Desktop];

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn a_click_chooses_the_item_under_it() {
    for kind in OWNERS {
        let (chosen, ()) = with_menu(kind, |_, menu| click_item(&menu, 2, false));
        assert_eq!(chosen, Some("open"), "{kind:?}");
        let (chosen, ()) = with_menu(kind, |_, menu| click_item(&menu, 1, true));
        assert_eq!(chosen, Some("copy"), "right button, {kind:?}");
    }
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn a_click_on_something_greyed_out_does_nothing() {
    let (chosen, open) = with_menu(Kind::Frame, |_, menu| {
        click_item(&menu, 3, false);
        std::thread::sleep(Duration::from_millis(150));
        menu.is_visible()
    });
    assert_eq!(chosen, None);
    assert!(open, "the menu closed");
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn a_slow_submenu_says_so_and_fills_itself() {
    let area = Rect {
        left: 200,
        top: 200,
        right: 700,
        bottom: 500,
    };
    let owner = window::create(OWNER_CLASS, Kind::Frame, area, false, Rc::new(Quiet)).unwrap();
    owner.show_at_its_place();
    let user = std::thread::spawn(|| {
        let shows = |name: &'static str| {
            wait_for(SOON, move || {
                let menus = windows(std::process::id(), MENU_CLASS);
                menus.into_iter().find(|m| title(m) == name)
            })
        };
        let menu = shows("More").expect("no menu opened");
        click_item(&menu, 0, false);
        let loading = shows("Loading…").is_some();
        let full = shows("Late").expect("the submenu was not filled");
        click_item(&full, 0, false);
        loading
    });
    let opened = std::cell::Cell::new(None);
    let more = Item::later("More", move || {
        let since = opened.get().unwrap_or_else(std::time::Instant::now);
        opened.set(Some(since));
        (since.elapsed() > Duration::from_millis(600)).then(|| vec![Item::new("Late", 7).into()])
    });
    let chosen = menu::show(
        &Factory::new().unwrap(),
        Theme::of(&Settings::default()),
        &owner,
        At::Point(300, 300),
        vec![more.into()],
    );
    assert!(user.join().unwrap(), "it did not say that it is loading");
    assert_eq!(chosen, Some(7));
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn the_menu_stays_in_front_of_its_window() {
    for kind in OWNERS {
        let (_, (at_first, later)) = with_menu(kind, move |owner, menu| {
            let at_first = is_above(&menu, &owner);
            // The taskbar does this whenever another window tries to cover it.
            if kind == Kind::Bar {
                owner.set_topmost(true);
            }
            std::thread::sleep(Duration::from_millis(100));
            (at_first, is_above(&menu, &owner))
        });
        assert!(at_first, "it opened behind, {kind:?}");
        assert!(later, "it went behind, {kind:?}");
    }
}
