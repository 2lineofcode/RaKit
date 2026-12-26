//! Mouse reports for programs that track the pointer (X10, UTF-8 and SGR encodings).

use alacritty_terminal::term::TermMode;

/// A pointer event; buttons are 0 left, 1 middle, 2 right.
#[derive(Clone, Copy)]
pub enum Mouse {
    Press(u8),
    Release(u8),
    Drag(u8),
    /// Movement with no button held.
    Move,
    Wheel {
        up: bool,
    },
}

/// The bytes for `event` at a zero-based cell, or `None` when this mode reports nothing.
pub(crate) fn report(
    mode: TermMode,
    row: usize,
    col: usize,
    event: Mouse,
    alt: bool,
    control: bool,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    let released = matches!(event, Mouse::Release(_));
    let code = match event {
        Mouse::Press(button @ 0..=2) | Mouse::Release(button @ 0..=2) => button,
        Mouse::Drag(button @ 0..=2)
            if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) =>
        {
            32 + button
        }
        Mouse::Move if mode.contains(TermMode::MOUSE_MOTION) => 35,
        Mouse::Wheel { up: true } => 64,
        Mouse::Wheel { up: false } => 65,
        _ => return None,
    };
    let mods = if alt { 8 } else { 0 } + if control { 16 } else { 0 };
    let (x, y) = (col + 1, row + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if released { 'm' } else { 'M' };
        return Some(format!("\x1b[<{};{x};{y}{end}", code + mods).into_bytes());
    }
    let code = if released { 3 } else { code };
    let mut bytes = vec![0x1b, b'[', b'M', 32 + code + mods];
    if mode.contains(TermMode::UTF8_MOUSE) {
        if x > 2015 || y > 2015 {
            return None;
        }
        for coordinate in [x, y] {
            let mut storage = [0; 4];
            let character = char::from_u32(32 + coordinate as u32)?;
            bytes.extend_from_slice(character.encode_utf8(&mut storage).as_bytes());
        }
    } else {
        if x > 223 || y > 223 {
            return None;
        }
        bytes.extend_from_slice(&[32 + x as u8, 32 + y as u8]);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from RaKit's `native_metal/mouse.rs` (cells there are one-based).
    #[test]
    fn mouse_reports_follow_protocol_and_tracking_mode() {
        let sgr = TermMode::SGR_MOUSE | TermMode::MOUSE_REPORT_CLICK;
        let send = |event, mode| report(mode, 4, 2, event, false, false);
        assert_eq!(send(Mouse::Press(0), sgr).unwrap(), b"\x1b[<0;3;5M");
        assert_eq!(
            report(sgr, 4, 2, Mouse::Release(2), false, true).unwrap(),
            b"\x1b[<18;3;5m"
        );
        assert!(send(Mouse::Drag(0), sgr).is_none());
        let drag = TermMode::SGR_MOUSE | TermMode::MOUSE_DRAG;
        assert_eq!(send(Mouse::Drag(0), drag).unwrap(), b"\x1b[<32;3;5M");
        assert!(send(Mouse::Move, drag).is_none());
        let motion = TermMode::MOUSE_MOTION;
        assert_eq!(send(Mouse::Move, motion).unwrap(), b"\x1b[MC#%");
        assert!(report(motion, 4, 223, Mouse::Wheel { up: true }, false, false).is_none());
        assert_eq!(
            report(
                motion | TermMode::UTF8_MOUSE,
                4,
                223,
                Mouse::Wheel { up: true },
                false,
                false
            )
            .unwrap(),
            b"\x1b[M`\xc4\x80%"
        );
        assert!(send(Mouse::Press(0), TermMode::empty()).is_none());
    }
}
