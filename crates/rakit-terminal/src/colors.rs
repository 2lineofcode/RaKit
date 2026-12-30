use alacritty_terminal::vte::ansi::{Color, NamedColor};

/// Colors used to resolve cells and to answer OSC color queries.
#[derive(Clone, Copy)]
pub struct Colors {
    pub foreground: u32,
    pub background: u32,
    pub selection: u32,
    pub selection_text: Option<u32>,
    pub highlight: u32,
    pub ansi: [u32; 16],
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            foreground: 0xdce2ea,
            background: 0x171b23,
            selection: 0x334d70,
            selection_text: None,
            highlight: 0x72562e,
            ansi: [
                0x151921, 0xeb7886, 0x9bc38d, 0xe7c384, 0x87abe8, 0xc99dde, 0x81c9ce, 0xd9dfe7,
                0x666f80, 0xff9aa3, 0xb6dfa8, 0xffda9c, 0xa4c6ff, 0xe6b8f9, 0x9ee5e9, 0xf7f9fc,
            ],
        }
    }
}

/// SGR 2: two thirds of the way from the background to the text color.
pub(super) fn dimmed(fg: u32, bg: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let channel = (((fg >> shift) & 0xff) * 2 + ((bg >> shift) & 0xff)) / 3;
        color | channel << shift
    })
}

pub(super) fn indexed_color(index: u8, palette: &Colors) -> u32 {
    match index {
        0..=15 => palette.ansi[index as usize],
        16..=231 => {
            let item = index as u32 - 16;
            let shade = |n| if n == 0 { 0 } else { 55 + n * 40 };
            (shade(item / 36) << 16) | (shade(item / 6 % 6) << 8) | shade(item % 6)
        }
        _ => (8 + 10 * (index as u32 - 232)) * 0x010101,
    }
}

pub(super) fn color(
    color: Color,
    overrides: &alacritty_terminal::term::color::Colors,
    palette: &Colors,
) -> u32 {
    let rgb = match color {
        Color::Spec(rgb) => Some(rgb),
        Color::Indexed(index) => overrides[index as usize],
        Color::Named(name) => overrides[name],
    };
    if let Some(rgb) = rgb {
        return u32::from(rgb.r) << 16 | u32::from(rgb.g) << 8 | u32::from(rgb.b);
    }
    match color {
        Color::Indexed(index) => indexed_color(index, palette),
        Color::Named(NamedColor::Background) => palette.background,
        Color::Named(name) if (name as usize) < palette.ansi.len() => palette.ansi[name as usize],
        _ => palette.foreground,
    }
}
