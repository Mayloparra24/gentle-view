//! Key chords the `key` command accepts.
//!
//! A chord is `[modifier+...]key`, for example `ctrl+shift+p`, `alt+f4` or `f5`,
//! and one argument may hold a sequence of chords separated by spaces
//! (`"ctrl+k ctrl+s"`), pressed in that order.
//!
//! Letters and digits become virtual-key codes, so `ctrl+s` is the same physical
//! key whatever the keyboard layout of the machine (a Spanish keyboard produces
//! `s` with the key Windows calls `VK_S`). A single other character is kept as a
//! character instead: only the keyboard layout of the *target* window knows
//! which key produces `/`, `,` or `ñ`, so the backend resolves it there.

use std::thread;
use std::time::Duration;

use crate::backend::{Backend, InputDelivery, Key, KeyChord, Modifiers, WindowHandle};

/// Named keys, as the user writes them to the virtual-key code Windows uses.
const NAMED_KEYS: [(&str, u16); 16] = [
    ("enter", 0x0D),
    ("esc", 0x1B),
    ("escape", 0x1B),
    ("tab", 0x09),
    ("space", 0x20),
    ("backspace", 0x08),
    ("delete", 0x2E),
    ("insert", 0x2D),
    ("home", 0x24),
    ("end", 0x23),
    ("pageup", 0x21),
    ("pagedown", 0x22),
    ("up", 0x26),
    ("down", 0x28),
    ("left", 0x25),
    ("right", 0x27),
];

/// Virtual-key code of the first function key, `f1`.
const F1: u16 = 0x70;

/// How many function keys Windows defines, `f1` to `f24`.
const FUNCTION_KEYS: u16 = 24;

/// What an unknown key is told it could have been, so the accepted names live
/// in one place.
const VALID_KEYS: &str = "enter, esc (or escape), tab, space, backspace, delete, insert, home, \
     end, pageup, pagedown, up, down, left, right, f1-f24, the letters a-z, the digits 0-9 and a \
     single other character such as / , . - [";

/// What the error says when the argument holds no chord at all.
const NO_CHORD: &str = "no chord to press: write one or more chords, for example ctrl+shift+p \
                        (separate a sequence with spaces: \"ctrl+k ctrl+s\")";

/// Parse every chord of one `key` argument, in the order they are pressed.
pub fn parse_chords(input: &str) -> Result<Vec<KeyChord>, String> {
    let mut chords = Vec::new();
    for token in input.split_whitespace() {
        chords.push(parse_chord(token)?);
    }
    if chords.is_empty() {
        return Err(NO_CHORD.to_string());
    }
    Ok(chords)
}

/// How long one chord of a sequence waits for the app to process the previous
/// one before the next arrives.
const CHORD_GAP: Duration = Duration::from_millis(30);

pub(crate) fn validate_background_keys(chords: &[KeyChord]) -> Result<(), &'static str> {
    let select_all = KeyChord {
        key: Key::Virtual(b'A' as u16),
        modifiers: Modifiers {
            control: true,
            ..Default::default()
        },
    };
    if chords == [select_all] {
        Ok(())
    } else {
        Err(
            "unsupported background shortcut: only a single Ctrl+A on a native Windows Edit HWND is supported",
        )
    }
}

/// Press every chord of a parsed sequence, in order.
///
/// A chord can open a palette or a menu whose own widget takes the following
/// keys, so each chord gets a moment before the next one arrives. This is what
/// the `key` command and the MCP `press_keys` tool both do.
pub fn press_chords<B: Backend + ?Sized>(
    backend: &B,
    window: WindowHandle,
    chords: &[KeyChord],
    delivery: InputDelivery,
) -> Result<(), String> {
    if delivery == InputDelivery::PostMessage {
        validate_background_keys(chords)?;
    }
    for (index, chord) in chords.iter().enumerate() {
        if index == 0 {
            backend.press_key(window, *chord, delivery)
        } else {
            thread::sleep(CHORD_GAP);
            backend.press_next_key(window, *chord, delivery)
        }
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Parse one `modifier+...+key` chord.
fn parse_chord(token: &str) -> Result<KeyChord, String> {
    let mut parts: Vec<&str> = token.split('+').collect();
    let key = parts.pop().expect("split always yields one part");
    let mut modifiers = Modifiers::default();
    for part in parts {
        apply_modifier(part, token, &mut modifiers)?;
    }
    if key.is_empty() {
        return Err(format!(
            "chord \"{token}\" has no key: write {token}<key>, for example ctrl+s"
        ));
    }
    Ok(KeyChord {
        key: parse_key(key)?,
        modifiers,
    })
}

fn apply_modifier(part: &str, token: &str, modifiers: &mut Modifiers) -> Result<(), String> {
    match part.to_lowercase().as_str() {
        "ctrl" | "control" => modifiers.control = true,
        "shift" => modifiers.shift = true,
        "alt" => modifiers.alt = true,
        "win" | "super" | "meta" => modifiers.super_key = true,
        unknown => {
            return Err(format!(
                "unknown modifier \"{unknown}\" in \"{token}\": valid modifiers are ctrl, shift, \
                 alt and win (aliases: super, meta)"
            ));
        }
    }
    Ok(())
}

fn parse_key(part: &str) -> Result<Key, String> {
    let mut characters = part.chars();
    let first = characters.next().expect("a key part is never empty");
    if characters.next().is_none() {
        // A letter or a digit has a virtual-key code of its own, so the same
        // chord presses the same physical key on every layout. Any other
        // character keeps its character: only the keyboard layout of the target
        // window knows which key produces it.
        return Ok(match first {
            'a'..='z' | 'A'..='Z' => Key::Virtual(first.to_ascii_uppercase() as u16),
            '0'..='9' => Key::Virtual(first as u16),
            other => Key::Character(other),
        });
    }

    let name = part.to_lowercase();
    if let Some((_, virtual_key)) = NAMED_KEYS.iter().find(|(named, _)| *named == name) {
        return Ok(Key::Virtual(*virtual_key));
    }
    if let Some(number) = function_key_number(&name) {
        return Ok(Key::Virtual(F1 + number - 1));
    }
    Err(format!(
        "unknown key \"{name}\": valid keys are {VALID_KEYS}"
    ))
}

/// `1` to `24` for `f1` to `f24`, and `None` for anything else.
fn function_key_number(name: &str) -> Option<u16> {
    let number: u16 = name.strip_prefix('f')?.parse().ok()?;
    (1..=FUNCTION_KEYS).contains(&number).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chord of a single key with no modifier held.
    fn plain(key: Key) -> KeyChord {
        KeyChord {
            key,
            modifiers: Modifiers::default(),
        }
    }

    #[test]
    fn a_chord_is_a_key_and_the_modifiers_held_with_it() {
        assert_eq!(
            parse_chords("ctrl+shift+p"),
            Ok(vec![KeyChord {
                key: Key::Virtual(0x50),
                modifiers: Modifiers {
                    control: true,
                    shift: true,
                    ..Modifiers::default()
                },
            }])
        );
        assert_eq!(
            parse_chords("alt+f4"),
            Ok(vec![KeyChord {
                key: Key::Virtual(0x73),
                modifiers: Modifiers {
                    alt: true,
                    ..Modifiers::default()
                },
            }])
        );
        assert_eq!(parse_chords("f5"), Ok(vec![plain(Key::Virtual(0x74))]));
    }

    #[test]
    fn chords_ignore_case() {
        let expected = parse_chords("ctrl+shift+p");
        for input in ["CTRL+SHIFT+P", "Ctrl+Shift+P", "cTrL+sHiFt+p"] {
            assert_eq!(parse_chords(input), expected, "{input} must parse the same");
        }
        assert_eq!(parse_chords("ENTER"), parse_chords("enter"));
    }

    #[test]
    fn a_space_separated_sequence_keeps_its_order() {
        let sequence = parse_chords("ctrl+k ctrl+s").expect("a sequence of two chords");

        assert_eq!(sequence.len(), 2);
        assert_eq!(sequence[0].key, Key::Virtual(0x4B));
        assert_eq!(sequence[1].key, Key::Virtual(0x53));
        assert!(sequence[0].modifiers.control && sequence[1].modifiers.control);
        assert_eq!(parse_chords("  f5\tesc  ").map(|c| c.len()), Ok(2));
    }

    #[test]
    fn named_keys_have_their_virtual_key_codes() {
        for (name, virtual_key) in [
            ("enter", 0x0D),
            ("esc", 0x1B),
            ("escape", 0x1B),
            ("tab", 0x09),
            ("space", 0x20),
            ("backspace", 0x08),
            ("delete", 0x2E),
            ("insert", 0x2D),
            ("home", 0x24),
            ("end", 0x23),
            ("pageup", 0x21),
            ("pagedown", 0x22),
            ("up", 0x26),
            ("down", 0x28),
            ("left", 0x25),
            ("right", 0x27),
            ("f1", 0x70),
            ("f12", 0x7B),
            ("f24", 0x87),
        ] {
            assert_eq!(
                parse_chords(name),
                Ok(vec![plain(Key::Virtual(virtual_key))]),
                "{name} must be virtual key {virtual_key:#04x}"
            );
        }
    }

    #[test]
    fn letters_and_digits_become_their_virtual_keys() {
        assert_eq!(parse_chords("a"), Ok(vec![plain(Key::Virtual(0x41))]));
        assert_eq!(parse_chords("z"), Ok(vec![plain(Key::Virtual(0x5A))]));
        assert_eq!(parse_chords("S"), Ok(vec![plain(Key::Virtual(0x53))]));
        assert_eq!(parse_chords("0"), Ok(vec![plain(Key::Virtual(0x30))]));
        assert_eq!(parse_chords("9"), Ok(vec![plain(Key::Virtual(0x39))]));
    }

    #[test]
    fn any_other_single_character_stays_a_character_for_the_layout() {
        for character in ['/', ',', '.', '-', '[', ']', ';', 'ñ'] {
            assert_eq!(
                parse_chords(&format!("ctrl+{character}")),
                Ok(vec![KeyChord {
                    key: Key::Character(character),
                    modifiers: Modifiers {
                        control: true,
                        ..Modifiers::default()
                    },
                }]),
                "ctrl+{character} must keep {character} for the target layout"
            );
        }
    }

    #[test]
    fn win_super_and_meta_are_the_same_modifier() {
        for name in ["win", "super", "meta"] {
            assert_eq!(
                parse_chords(&format!("{name}+d")),
                Ok(vec![KeyChord {
                    key: Key::Virtual(0x44),
                    modifiers: Modifiers {
                        super_key: true,
                        ..Modifiers::default()
                    },
                }]),
                "{name} must be the Windows key"
            );
        }
    }

    #[test]
    fn every_modifier_can_be_combined() {
        let chord = parse_chords("ctrl+alt+shift+win+x").expect("four modifiers and a key");

        assert_eq!(
            chord,
            vec![KeyChord {
                key: Key::Virtual(0x58),
                modifiers: Modifiers {
                    control: true,
                    shift: true,
                    alt: true,
                    super_key: true,
                },
            }]
        );
    }

    #[test]
    fn an_unknown_key_name_lists_the_valid_ones() {
        let error = parse_chords("ctrl+foo").expect_err("foo is no key");

        assert_eq!(
            error,
            format!("unknown key \"foo\": valid keys are {VALID_KEYS}")
        );
        assert!(
            error.contains("enter") && error.contains("f1-f24") && error.contains("a-z"),
            "the error must list the valid names, got: {error}"
        );
    }

    #[test]
    fn an_unknown_modifier_is_rejected() {
        assert_eq!(
            parse_chords("ctrl+p+q").expect_err("p is no modifier"),
            "unknown modifier \"p\" in \"ctrl+p+q\": valid modifiers are ctrl, shift, alt and \
             win (aliases: super, meta)"
        );
        assert!(
            parse_chords("control+a").is_ok(),
            "control is an accepted spelling of ctrl"
        );
    }

    #[test]
    fn an_empty_sequence_is_rejected() {
        let expected = "no chord to press: write one or more chords, for example ctrl+shift+p \
                        (separate a sequence with spaces: \"ctrl+k ctrl+s\")";

        assert_eq!(parse_chords("").expect_err("nothing to press"), expected);
        assert_eq!(parse_chords("   ").expect_err("nothing to press"), expected);
    }

    #[test]
    fn a_chord_without_a_key_is_rejected() {
        assert_eq!(
            parse_chords("ctrl+").expect_err("no key after the modifiers"),
            "chord \"ctrl+\" has no key: write ctrl+<key>, for example ctrl+s"
        );
    }
}
