//! Menu rows for things that Windows and other programs offer for a file.

use std::rc::Rc;

use crate_win::files::{Opener, ShellEntry, ShellSub, ShellThen};
use crate_win::icons;
use crate_win::shell_menu::HostedMenu;

use crate::menu::{Entry, Item};

/// Everything in a shell menu, drawn by Crate. `choose` turns the number of a
/// command into a choice. `None` while the menu is still loading.
pub fn shell<T: 'static>(
    menu: &Rc<HostedMenu>,
    of: Option<ShellSub>,
    choose: fn(u32) -> T,
) -> Option<Vec<Entry<T>>> {
    let row = |entry| match entry {
        ShellEntry::Line => Entry::Line,
        ShellEntry::Item {
            text,
            icon,
            enabled,
            ticked,
            then,
        } => {
            let item = match then {
                ShellThen::Run(id) => Item::new(text, choose(id)),
                ShellThen::Open(sub) => {
                    let menu = menu.clone();
                    Item::later(text, move || shell(&menu, Some(sub), choose))
                }
            };
            let item = item.icon(icon.map(Rc::new)).enabled(enabled).tick(ticked);
            Entry::Item(item)
        }
    };
    Some(menu.entries(of)?.into_iter().map(row).collect())
}

/// The programs that can open a file, by their place in the list.
pub fn openers<T>(openers: &[Opener], size: i32, choose: fn(usize) -> T) -> Vec<Entry<T>> {
    let row = |(i, o): (usize, &Opener)| {
        let icon = icons::from_path(&o.program, size, false).map(Rc::new);
        Entry::Item(Item::new(o.name.clone(), choose(i)).icon(icon))
    };
    openers.iter().enumerate().map(row).collect()
}
