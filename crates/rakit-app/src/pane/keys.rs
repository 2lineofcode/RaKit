//! Keystrokes to the bytes a terminal program reads, as RaKit's raw keyboard encodes them.

use gpui::Keystroke;

/// `None` leaves the key to the text input (typing, IME, app shortcuts).
///
/// `option_meta` says whether the held Option key sends Meta. `shell` is Shell input mode,
/// where Shift+Return stays a plain return.
pub(super) fn encode(
    key: &Keystroke,
    application_cursor: bool,
    option_meta: bool,
    shell: bool,
) -> Option<Vec<u8>> {
    let mods = key.modifiers;
    if mods.platform {
        return None;
    }
    let (shift, alt, control) = (mods.shift, mods.alt, mods.control);
    let modifier = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(control);
    let name = key.key.as_str();

    let letter = match name {
        "up" => Some(('A', false)),
        "down" => Some(('B', false)),
        "right" => Some(('C', false)),
        "left" => Some(('D', false)),
        "home" => Some(('H', false)),
        "end" => Some(('F', false)),
        "f1" => Some(('P', true)),
        "f2" => Some(('Q', true)),
        "f3" => Some(('R', true)),
        "f4" => Some(('S', true)),
        _ => None,
    };
    if let Some((end, function)) = letter {
        return Some(if modifier != 1 {
            format!("\x1b[1;{modifier}{end}").into_bytes()
        } else {
            let lead = if function || application_cursor {
                'O'
            } else {
                '['
            };
            format!("\x1b{lead}{end}").into_bytes()
        });
    }
    let tilde = match name {
        "insert" if shift || control => return None,
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    };
    if let Some(number) = tilde {
        return Some(if modifier == 1 {
            format!("\x1b[{number}~").into_bytes()
        } else {
            format!("\x1b[{number};{modifier}~").into_bytes()
        });
    }

    let prefixed = |byte: u8| Some(if alt { vec![0x1b, byte] } else { vec![byte] });
    match name {
        "backspace" => return prefixed(if control { 0x08 } else { 0x7f }),
        "enter" if !shell && shift && !control && !alt => return Some(vec![b'\n']),
        "enter" => return prefixed(b'\r'),
        "tab" if shift => return Some(b"\x1b[Z".to_vec()),
        "tab" => return Some(vec![b'\t']),
        "escape" => return prefixed(0x1b),
        _ => {}
    }

    let character = if name == "space" {
        ' '
    } else {
        let mut characters = name.chars();
        let (first, None) = (characters.next()?, characters.next()) else {
            return None;
        };
        first
    };
    if control && (!alt || option_meta) {
        let byte = match character {
            'a'..='z' | 'A'..='Z' | '@' | '[' | '\\' | ']' | '^' | '_' => {
                Some(character.to_ascii_uppercase() as u8 & 0x1f)
            }
            ' ' | '2' => Some(0),
            '3'..='7' => Some(character as u8 - b'0' + 24),
            '8' | '?' => Some(0x7f),
            _ => None,
        };
        if let Some(byte) = byte {
            return prefixed(byte);
        }
    }
    if alt && option_meta && character.is_ascii() {
        let character = if shift {
            character.to_ascii_uppercase()
        } else {
            character
        };
        return Some(vec![0x1b, character as u8]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::encode;
    use gpui::Keystroke;

    fn bytes(key: &'static str, application: bool, meta: bool, shell: bool) -> Option<Vec<u8>> {
        encode(&Keystroke::parse(key).unwrap(), application, meta, shell)
    }

    fn plain(key: &'static str) -> Option<String> {
        bytes(key, false, false, false).map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn cursor_function_and_editing_keys_follow_modes_and_modifiers() {
        assert_eq!(bytes("alt-left", false, false, true).unwrap(), b"\x1b[1;3D");
        assert_eq!(plain("up").as_deref(), Some("\x1b[A"));
        assert_eq!(bytes("up", true, false, false).unwrap(), b"\x1bOA");
        assert_eq!(bytes("home", true, false, false).unwrap(), b"\x1bOH");
        assert_eq!(
            bytes("ctrl-right", true, false, false).unwrap(),
            b"\x1b[1;5C"
        );
        assert_eq!(plain("shift-alt-left").as_deref(), Some("\x1b[1;4D"));
        assert_eq!(plain("f1").as_deref(), Some("\x1bOP"));
        assert_eq!(plain("shift-f4").as_deref(), Some("\x1b[1;2S"));
        assert_eq!(plain("f5").as_deref(), Some("\x1b[15~"));
        assert_eq!(plain("f12").as_deref(), Some("\x1b[24~"));
        assert_eq!(plain("insert").as_deref(), Some("\x1b[2~"));
        assert_eq!(plain("shift-insert"), None);
        assert_eq!(plain("ctrl-delete").as_deref(), Some("\x1b[3;5~"));
        assert_eq!(plain("pagedown").as_deref(), Some("\x1b[6~"));
    }

    #[test]
    fn return_tab_escape_and_backspace_keep_their_modifiers() {
        assert_eq!(plain("enter").as_deref(), Some("\r"));
        assert_eq!(plain("shift-enter").as_deref(), Some("\n"));
        assert_eq!(bytes("shift-enter", false, false, true).unwrap(), b"\r");
        assert_eq!(plain("alt-enter").as_deref(), Some("\x1b\r"));
        assert_eq!(plain("shift-tab").as_deref(), Some("\x1b[Z"));
        assert_eq!(plain("alt-backspace").as_deref(), Some("\x1b\x7f"));
        assert_eq!(plain("ctrl-backspace").as_deref(), Some("\x08"));
        assert_eq!(plain("alt-escape").as_deref(), Some("\x1b\x1b"));
    }

    #[test]
    fn control_and_meta_characters() {
        assert_eq!(plain("ctrl-c").as_deref(), Some("\x03"));
        assert_eq!(plain("ctrl-space").as_deref(), Some("\0"));
        assert_eq!(plain("ctrl-[").as_deref(), Some("\x1b"));
        assert_eq!(plain("ctrl-4").as_deref(), Some("\x1c"));
        // Without Meta, Option composes characters in the text input.
        assert_eq!(plain("alt-b"), None);
        assert_eq!(plain("ctrl-alt-a"), None);
        assert_eq!(bytes("alt-b", false, true, false).unwrap(), b"\x1bb");
        assert_eq!(bytes("alt-shift-b", false, true, false).unwrap(), b"\x1bB");
        assert_eq!(
            bytes("ctrl-alt-a", false, true, false).unwrap(),
            b"\x1b\x01"
        );
        assert_eq!(plain("a"), None);
        assert_eq!(plain("cmd-v"), None);
    }
}
