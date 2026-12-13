//! Desktop keyboard shortcuts on a live key press: which configured [`ShortcutAction`] it is, on
//! every host. The native shell and the browser desktop resolve presses through this one table and
//! key translation, so a chord means the same everywhere and a rebind reaches both.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ui::shortcut_table::{FixedAction, KeyChord, ShortcutAction, ShortcutConfig};
use ui::winit::event::Modifiers;
use ui::winit::keyboard::{Key, ModifiersState, NamedKey};

/// The desktop's one shortcut table, shared: what the shell matches a press against, what it shows
/// beside its rows, and what a person's rebinding changes for both at once.
pub type Shared = Rc<RefCell<ShortcutConfig>>;

/// Match a persisted shortcut against a live winit key event.
/// The native compositor uses this for session-owned bindings too. Keeping that path on the same
/// key-name translation as the shortcut editor avoids claiming a configured named key before a
/// client sees it and then failing to perform its action.
pub fn shortcut_chord_matches(logical_key: &Key, modifiers: Modifiers, chord: &KeyChord) -> bool {
    let state = modifiers.state();
    let key_matches = shortcut_key_name(logical_key).is_some_and(|key| {
        chord.key.eq_ignore_ascii_case(&key)
            || state.shift_key()
                && unshifted_shortcut_key(&key)
                    .is_some_and(|base| chord.key.eq_ignore_ascii_case(&base))
    });
    key_matches
        && chord.modifiers.contains("Super") == state.super_key()
        && chord.modifiers.contains("Ctrl") == state.control_key()
        && chord.modifiers.contains("Alt") == state.alt_key()
        && chord.modifiers.contains("Shift") == state.shift_key()
}

/// Winit reports the logical character produced by Shift, while shortcut configuration stores the
/// punctuation printed on the key: the mark a US keyboard's key types alone.
fn unshifted_shortcut_key(key: &str) -> Option<String> {
    let mut chars = key.chars();
    let (Some(shifted), None) = (chars.next(), chars.next()) else {
        return None;
    };
    tilo_ui_base::keycaps::us_unshifted(shifted).map(String::from)
}

/// The sole configurable shortcut resolver. The input pre-router owns a press exactly when this
/// returns an action; the dispatcher performs that result.
pub fn configured_shortcut_action(
    shortcuts: &ShortcutConfig,
    logical_key: &Key,
    modifiers: Modifiers,
) -> Option<ShortcutAction> {
    readings(logical_key, modifiers)
        .find_map(|modifiers| {
            shortcuts.bindings.iter().find_map(|(action, chord)| {
                shortcut_chord_matches(logical_key, modifiers, chord).then_some(*action)
            })
        })
        .or_else(|| is_bare_f11(logical_key, modifiers).then_some(ShortcutAction::ToggleFullscreen))
}

/// The modifiers a press is read with, the likelier first. A mark the person's layout types with
/// Shift (`/` and `=` are Shift+7 and Shift+0 on a German keyboard) is that mark, as the guide
/// names it: Shift was the layout's, so Super with the keys that type `/` is Super+/. The press as
/// it came is read after that, so Shift+/ on a US keyboard, which types `?`, is still Shift+/.
fn readings(logical_key: &Key, modifiers: Modifiers) -> impl Iterator<Item = Modifiers> {
    let state = modifiers.state();
    let typed_mark = matches!(logical_key, Key::Character(text)
        if text.chars().count() == 1
            && text.chars().all(|ch| ch.is_ascii_punctuation()));
    let layouts =
        (typed_mark && state.shift_key()).then(|| state.difference(ModifiersState::SHIFT).into());
    layouts.into_iter().chain(std::iter::once(modifiers))
}

/// The fixed action a live key press asks for, from the fixed table: a chord Settings cannot
/// rebind, answered before any application and before the person's own bindings. `None` for a chord
/// the keys answer where they are resolved (the window walk, the workspace steps, the display
/// sheet) or that nothing dispatches.
pub fn fixed_shortcut_action(logical_key: &Key, modifiers: Modifiers) -> Option<FixedAction> {
    readings(logical_key, modifiers).find_map(|modifiers| {
        let chord = chord_as_pressed(logical_key, modifiers)?;
        ui::shortcut_table::fixed_action(&chord)
    })
}

/// F11 is every desktop's full-screen key; it toggles the same real fullscreen as the configurable
/// chord, unless the person bound it to something else.
fn is_bare_f11(logical_key: &Key, modifiers: Modifiers) -> bool {
    *logical_key == Key::Named(NamedKey::F11) && modifiers.state().is_empty()
}

fn shortcut_key_name(logical_key: &Key) -> Option<String> {
    let name = match logical_key {
        Key::Character(key) if key.as_str() == " " => "space".to_string(),
        Key::Character(key) if key.chars().count() == 1 => key.to_ascii_lowercase(),
        Key::Named(named) => match named {
            NamedKey::ArrowLeft => "left",
            NamedKey::ArrowRight => "right",
            NamedKey::ArrowUp => "up",
            NamedKey::ArrowDown => "down",
            NamedKey::Tab => "tab",
            // Bare Escape dismisses what the desktop has open; the fixed table's way out of a
            // remote session names it with Super.
            NamedKey::Escape => "escape",
            NamedKey::Enter => "enter",
            NamedKey::Space => "space",
            NamedKey::Home => "home",
            NamedKey::End => "end",
            NamedKey::PageUp => "pageup",
            NamedKey::PageDown => "pagedown",
            NamedKey::Backspace => "backspace",
            NamedKey::Delete => "delete",
            NamedKey::Insert => "insert",
            NamedKey::PrintScreen => "printscreen",
            NamedKey::F1 => "f1",
            NamedKey::F2 => "f2",
            NamedKey::F3 => "f3",
            NamedKey::F4 => "f4",
            NamedKey::F5 => "f5",
            NamedKey::F6 => "f6",
            NamedKey::F7 => "f7",
            NamedKey::F8 => "f8",
            NamedKey::F9 => "f9",
            NamedKey::F10 => "f10",
            NamedKey::F11 => "f11",
            NamedKey::F12 => "f12",
            _ => return None,
        }
        .to_string(),
        _ => return None,
    };
    Some(name)
}

/// The chord a press is, read as the desktop's tables read it: a mark the layout typed with Shift
/// is named without it, so a chord caught on any layout is the one that layout's keys press again.
pub fn shortcut_chord_from_event(logical_key: &Key, modifiers: Modifiers) -> Option<KeyChord> {
    let modifiers = readings(logical_key, modifiers).next()?;
    chord_as_pressed(logical_key, modifiers)
}

fn chord_as_pressed(logical_key: &Key, modifiers: Modifiers) -> Option<KeyChord> {
    let key = shortcut_key_name(logical_key)?;
    let state = modifiers.state();
    let mut names = BTreeSet::new();
    if state.super_key() {
        names.insert("Super".to_string());
    }
    if state.control_key() {
        names.insert("Ctrl".to_string());
    }
    if state.alt_key() {
        names.insert("Alt".to_string());
    }
    if state.shift_key() {
        names.insert("Shift".to_string());
    }
    Some(KeyChord {
        modifiers: names,
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native(logical: &Key, state: ModifiersState) -> Option<ShortcutAction> {
        configured_shortcut_action(&ShortcutConfig::default(), logical, state.into())
    }

    tilo_test_env::scenario! {
        fn the_native_shell_resolves_chords_from_the_shortcut_table;

        phase the_native_shell_resolves_configured_chords;
        {
            let sup = ModifiersState::SUPER;
            assert_eq!(
                native(&Key::Named(NamedKey::ArrowUp), sup),
                Some(ShortcutAction::MaximizeWindow)
            );
            assert_eq!(
                native(
                    &Key::Named(NamedKey::ArrowUp),
                    sup | ModifiersState::CONTROL
                ),
                Some(ShortcutAction::PreviousStrip)
            );
            assert_eq!(
                native(&Key::Character("3".into()), sup).and_then(ShortcutAction::focus_strip_index),
                Some(2)
            );
        }

        phase a_mark_the_layout_types_with_shift_is_the_chord_the_guide_names;
        // A mark the layout types with Shift is the mark the chord names, as the guide shows it: on a
        // German keyboard Super with the keys that type `/` , `=` and `[` (Shift+7, Shift+0, AltGr+8)
        // is Super+/ , Super+= and Super+[ . On a US keyboard Shift+/ types `?` and stays Shift+/ .
        {
            let sup = ModifiersState::SUPER;
            let shift = ModifiersState::SHIFT;
            let mark = |text: &str| Key::Character(text.into());
            assert_eq!(
                native(&mark("/"), sup | shift),
                Some(ShortcutAction::SaySomething)
            );
            assert_eq!(
                native(&mark("="), sup | shift),
                Some(ShortcutAction::ResizeWider)
            );
            assert_eq!(
                native(&mark("="), sup | shift | ModifiersState::ALT),
                Some(ShortcutAction::MagnifierZoomIn)
            );
            assert_eq!(native(&mark("["), sup), Some(ShortcutAction::AttachTabLeft));
            assert_eq!(
                native(&mark("?"), sup | shift),
                Some(ShortcutAction::ShortcutHelp)
            );
            assert_eq!(native(&mark("/"), sup), Some(ShortcutAction::SaySomething));
            // A letter keeps its Shift: Super+Shift+S is the capture, not the strips.
            assert_eq!(
                fixed_shortcut_action(&mark("S"), (sup | shift).into()),
                Some(FixedAction::CaptureScreenshot)
            );
            // A chord caught for a rebinding is the one the same keys press again.
            assert_eq!(
                shortcut_chord_from_event(&mark("/"), (sup | shift).into()),
                KeyChord::parse("Super+/").ok()
            );
        }
    }
}
