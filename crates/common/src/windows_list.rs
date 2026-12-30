//! Which windows deserve a taskbar button.

/// Plain facts about a top-level window, gathered by `crate-win`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowFacts {
    pub visible: bool,
    pub has_owner: bool,
    pub tool_window: bool,
    pub app_window: bool,
    pub no_activate: bool,
    /// Hidden by the desktop window manager, for example a suspended Store
    /// app or a window on another virtual desktop.
    pub cloaked: bool,
    pub has_title: bool,
}

/// The rule Microsoft documents for taskbar buttons, plus cloaking.
pub fn wants_button(w: &WindowFacts) -> bool {
    if !w.visible || w.cloaked || !w.has_title {
        return false;
    }
    if w.app_window {
        return true;
    }
    !w.has_owner && !w.tool_window && !w.no_activate
}

/// Keep buttons where they were. New windows go on the end.
pub fn merge_order<T: PartialEq + Copy>(previous: &[T], current: &[T]) -> Vec<T> {
    let mut merged: Vec<T> = previous
        .iter()
        .copied()
        .filter(|w| current.contains(w))
        .collect();
    for w in current {
        if !merged.contains(w) {
            merged.push(*w);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal() -> WindowFacts {
        WindowFacts {
            visible: true,
            has_title: true,
            ..Default::default()
        }
    }

    #[test]
    fn ordinary_windows_get_a_button() {
        assert!(wants_button(&normal()));
    }

    #[test]
    fn hidden_cloaked_and_untitled_windows_do_not() {
        for f in [
            WindowFacts {
                visible: false,
                ..normal()
            },
            WindowFacts {
                cloaked: true,
                ..normal()
            },
            WindowFacts {
                has_title: false,
                ..normal()
            },
        ] {
            assert!(!wants_button(&f), "{f:?}");
        }
    }

    #[test]
    fn dialogs_and_tool_windows_do_not() {
        for f in [
            WindowFacts {
                has_owner: true,
                ..normal()
            },
            WindowFacts {
                tool_window: true,
                ..normal()
            },
            WindowFacts {
                no_activate: true,
                ..normal()
            },
        ] {
            assert!(!wants_button(&f), "{f:?}");
        }
    }

    #[test]
    fn app_window_style_overrides_ownership() {
        assert!(wants_button(&WindowFacts {
            has_owner: true,
            app_window: true,
            ..normal()
        }));
    }

    #[test]
    fn order_is_stable() {
        assert_eq!(merge_order(&[1, 2, 3], &[3, 4, 1]), vec![1, 3, 4]);
        assert_eq!(merge_order::<i32>(&[], &[2, 1]), vec![2, 1]);
    }
}
