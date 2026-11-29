//! Key bindings, shared by every window, and the shortcut hint built from them.

use gpui::Keystroke;

use crate::talk::Action;

/// Keys that trigger one action, with or without Alt held.
pub struct Binding {
    /// Any of these keys triggers the action. They are gpui's key names, such as `right` or `?`.
    pub keys: &'static [&'static str],
    /// Whether Alt must be held. Keys without Alt are for navigation and core app controls.
    pub alt: bool,
    /// What the keys do.
    pub action: Action,
    /// What the shortcut hint says the keys do.
    pub does: &'static str,
}

/// Every binding, in the order the shortcut hint lists them.
pub const BINDINGS: &[Binding] = &[
    Binding {
        keys: &["right", "space", "pagedown", "l"],
        alt: false,
        action: Action::Next,
        does: "next slide",
    },
    Binding {
        keys: &["left", "pageup", "h"],
        alt: false,
        action: Action::Previous,
        does: "previous slide",
    },
    Binding {
        keys: &["down", "j"],
        alt: false,
        action: Action::Down,
        does: "next slide, or down a row in the overview",
    },
    Binding {
        keys: &["up", "k"],
        alt: false,
        action: Action::Up,
        does: "previous slide, or up a row in the overview",
    },
    Binding {
        keys: &["home"],
        alt: false,
        action: Action::First,
        does: "first slide",
    },
    Binding {
        keys: &["end"],
        alt: false,
        action: Action::Last,
        does: "last slide",
    },
    Binding {
        keys: &["tab"],
        alt: false,
        action: Action::Overview,
        does: "overview of all slides",
    },
    Binding {
        keys: &["g"],
        alt: false,
        action: Action::GoTo,
        does: "go to a slide: type its number, then Enter",
    },
    Binding {
        keys: &["enter"],
        alt: false,
        action: Action::Confirm,
        does: "confirm",
    },
    Binding {
        keys: &["backspace"],
        alt: false,
        action: Action::Backspace,
        does: "delete a digit",
    },
    Binding {
        keys: &["b", "."],
        alt: false,
        action: Action::Blank,
        does: "blank the audience, or show it again",
    },
    Binding {
        keys: &["f"],
        alt: false,
        action: Action::Fullscreen,
        does: "toggle fullscreen",
    },
    Binding {
        keys: &["?"],
        alt: false,
        action: Action::Help,
        does: "show or hide these shortcuts",
    },
    Binding {
        keys: &["escape"],
        alt: false,
        action: Action::Cancel,
        does: "close",
    },
    Binding {
        keys: &["q"],
        alt: false,
        action: Action::Quit,
        does: "quit, when pressed twice",
    },
    Binding {
        keys: &["f"],
        alt: true,
        action: Action::Freeze,
        does: "freeze the audience, or let it follow again",
    },
    Binding {
        keys: &["l"],
        alt: true,
        action: Action::Laser,
        does: "laser pointer: point with the mouse, and drag to draw",
    },
    Binding {
        keys: &["e"],
        alt: true,
        action: Action::Erase,
        does: "erase the ink on the current slide",
    },
    Binding {
        keys: &["s"],
        alt: true,
        action: Action::StartTimer,
        does: "start the timer",
    },
    Binding {
        keys: &["p"],
        alt: true,
        action: Action::PauseTimer,
        does: "pause or resume the timer",
    },
    Binding {
        keys: &["r"],
        alt: true,
        action: Action::ResetTimer,
        does: "reset the timer",
    },
    Binding {
        keys: &["v"],
        alt: true,
        action: Action::Layout,
        does: "switch the presenter layout",
    },
    Binding {
        keys: &["+", "="],
        alt: true,
        action: Action::BiggerNotes,
        does: "larger notes",
    },
    Binding {
        keys: &["-"],
        alt: true,
        action: Action::SmallerNotes,
        does: "smaller notes",
    },
    Binding {
        keys: &["x"],
        alt: true,
        action: Action::Swap,
        does: "swap the two windows' views",
    },
    Binding {
        keys: &["m"],
        alt: true,
        action: Action::MoveAudience,
        does: "move the audience to the next monitor",
    },
];

/// The digit keys, in order from 0. They type a slide number after `g`.
const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// The action bound to `keystroke`. Shift is ignored, since `?` and `+` need it.
/// Ctrl and Super combinations belong to the system.
pub fn action_for(keystroke: &Keystroke) -> Option<Action> {
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.platform {
        return None;
    }
    let key = keystroke.key.as_str();
    if !modifiers.alt
        && let Some(digit) = DIGITS.iter().position(|&d| d == key)
    {
        return Some(Action::Digit(digit as u8));
    }
    BINDINGS
        .iter()
        .find(|binding| binding.alt == modifiers.alt && binding.keys.contains(&key))
        .map(|binding| binding.action)
}

/// How the shortcut hint names `key`: `l` for a letter, `Right` for an arrow, `?` for a sign.
pub fn label(key: &'static str) -> &'static str {
    match key {
        "right" => "Right",
        "left" => "Left",
        "down" => "Down",
        "up" => "Up",
        "space" => "Space",
        "pagedown" => "PageDown",
        "pageup" => "PageUp",
        "home" => "Home",
        "end" => "End",
        "tab" => "Tab",
        "enter" => "Enter",
        "backspace" => "Backspace",
        "escape" => "Escape",
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::*;

    /// The action for a keystroke in gpui's notation, such as `alt-x`.
    fn action(keystroke: &'static str) -> Option<Action> {
        action_for(&Keystroke::parse(keystroke).unwrap())
    }

    #[test]
    fn clicker_keys_navigate() {
        assert_eq!(action("pagedown"), Some(Action::Next));
        assert_eq!(action("pageup"), Some(Action::Previous));
    }

    #[test]
    fn vim_keys_navigate() {
        assert_eq!(action("l"), Some(Action::Next));
        assert_eq!(action("h"), Some(Action::Previous));
        for key in ["j", "down"] {
            assert_eq!(action(key), Some(Action::Down), "{key}");
        }
        for key in ["k", "up"] {
            assert_eq!(action(key), Some(Action::Up), "{key}");
        }
    }

    #[test]
    fn digits_type_numbers() {
        assert_eq!(action("7"), Some(Action::Digit(7)));
        assert_eq!(action("alt-7"), None);
    }

    #[test]
    fn swap_needs_alt() {
        assert_eq!(action("x"), None);
        assert_eq!(action("alt-x"), Some(Action::Swap));
    }

    #[test]
    fn the_laser_needs_alt() {
        assert_eq!(action("alt-l"), Some(Action::Laser));
        assert_eq!(action("l"), Some(Action::Next));
    }

    #[test]
    fn moving_the_audience_needs_alt() {
        assert_eq!(action("alt-m"), Some(Action::MoveAudience));
        assert_eq!(action("m"), None);
    }

    #[test]
    fn erasing_needs_alt() {
        assert_eq!(action("alt-e"), Some(Action::Erase));
        assert_eq!(action("e"), None);
    }

    #[test]
    fn alt_does_not_reach_the_plain_layer() {
        assert_eq!(action("f"), Some(Action::Fullscreen));
        assert_eq!(action("alt-space"), None);
    }

    #[test]
    fn shift_is_ignored_and_ctrl_and_super_are_not() {
        let question = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: "?".into(),
            key_char: Some("?".into()),
        };
        assert_eq!(action_for(&question), Some(Action::Help));
        assert_eq!(action("ctrl-q"), None);
        assert_eq!(action("super-q"), None);
    }

    #[test]
    fn no_key_is_bound_twice_in_one_layer() {
        for (i, a) in BINDINGS.iter().enumerate() {
            for b in &BINDINGS[i + 1..] {
                let shared = a.keys.iter().find(|key| b.keys.contains(key));
                assert!(a.alt != b.alt || shared.is_none(), "{shared:?}");
            }
        }
    }

    #[test]
    fn every_bound_key_is_one_gpui_parses() {
        for binding in BINDINGS {
            for key in binding.keys {
                assert_eq!(Keystroke::parse(key).unwrap().key, *key);
            }
        }
    }

    #[test]
    fn labels_read_like_the_keyboard() {
        assert_eq!(label("l"), "l");
        assert_eq!(label("right"), "Right");
        assert_eq!(label("?"), "?");
        assert_eq!(label("pagedown"), "PageDown");
    }
}
