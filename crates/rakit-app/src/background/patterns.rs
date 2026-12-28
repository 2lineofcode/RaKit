//! The ASCII animations: pure functions from a moment in time to a character grid.

use std::f32::consts::{PI, TAU};

pub(super) const COLUMNS: usize = 56;
pub(super) const ROWS: usize = 28;
/// A terminal cell is about this much wider than it is tall.
pub(super) const CELL_WIDTH: f32 = 0.6;
pub(super) const LINE_HEIGHT: f32 = 1.15;

#[derive(Clone, Copy)]
pub(super) enum Pattern {
    /// Petal rings: petals, rings.
    Flower(f32, usize),
    /// Spiral arms: arms, twist.
    Spiral(f32, f32),
    /// Nested polygons flying outwards: sides, spin.
    Tunnel(f32, f32),
    /// Rings from one or more drops: drops.
    Ripple(usize),
    /// A turning knot: horizontal and vertical frequency.
    Orbit(f32, f32),
    /// Stacked waves: count, frequency.
    Waves(usize, f32),
    /// Falling glyphs.
    Rain(&'static str),
    /// Drifting dots: speed; positive falls, negative rises.
    Drift(f32),
    /// Stars flying towards the viewer.
    Stars,
    Plasma(f32),
    Donut,
    Cube,
    Sphere,
    Helix,
    Radar,
}

use Pattern::*;

/// Picker key, name, and pattern, in picker order.
pub(super) const PRESETS: &[(&str, &str, Pattern)] = &[
    ("ascii-rosette", "Rosette", Flower(5., 4)),
    ("ascii-lotus", "Lotus", Flower(8., 3)),
    ("ascii-clover", "Clover", Flower(3., 3)),
    ("ascii-mandala", "Mandala", Flower(12., 4)),
    ("ascii-galaxy", "Galaxy", Spiral(2., 0.45)),
    ("ascii-pinwheel", "Pinwheel", Spiral(4., 0.15)),
    ("ascii-vortex", "Vortex", Spiral(3., 0.8)),
    ("ascii-hypnosis", "Hypnosis", Spiral(1., 1.1)),
    ("ascii-square-tunnel", "Square Tunnel", Tunnel(4., 0.4)),
    ("ascii-hex-gate", "Hex Gate", Tunnel(6., -0.3)),
    ("ascii-triangle-gate", "Triangle Gate", Tunnel(3., 0.5)),
    ("ascii-portal", "Portal", Tunnel(16., 0.2)),
    ("ascii-ripple", "Ripple", Ripple(1)),
    ("ascii-twin-ripple", "Twin Ripple", Ripple(2)),
    ("ascii-raindrops", "Raindrops", Ripple(3)),
    ("ascii-trefoil", "Trefoil", Orbit(2., 1.)),
    ("ascii-lissajous", "Lissajous", Orbit(5., 4.)),
    ("ascii-figure-eight", "Figure Eight", Orbit(1., 2.)),
    ("ascii-weave", "Weave", Orbit(5., 3.)),
    ("ascii-ocean", "Ocean", Waves(5, 1.)),
    ("ascii-silk", "Silk", Waves(9, 0.6)),
    ("ascii-signal", "Signal", Waves(2, 2.6)),
    ("ascii-binary-rain", "Binary Rain", Rain("01")),
    ("ascii-hex-rain", "Hex Rain", Rain("0123456789ABCDEF")),
    ("ascii-code-rain", "Code Rain", Rain("{}[]()<>/=;:$#&|")),
    ("ascii-snow", "Snow", Drift(1.6)),
    ("ascii-bubbles", "Bubbles", Drift(-1.3)),
    ("ascii-starfield", "Starfield", Stars),
    ("ascii-plasma", "Plasma", Plasma(1.)),
    ("ascii-clouds", "Clouds", Plasma(0.45)),
    ("ascii-donut", "Donut", Donut),
    ("ascii-cube", "Cube", Cube),
    ("ascii-globe", "Globe", Sphere),
    ("ascii-helix", "Helix", Helix),
    ("ascii-radar", "Radar", Radar),
];

struct Grid([[u8; COLUMNS]; ROWS]);

impl Grid {
    /// Fill each cell from its position, in rows from the center.
    fn shade(&mut self, glyph: impl Fn(f32, f32) -> u8) {
        for (row, line) in self.0.iter_mut().enumerate() {
            for (column, cell) in line.iter_mut().enumerate() {
                let x = (column as f32 + 0.5 - COLUMNS as f32 / 2.) * CELL_WIDTH / LINE_HEIGHT;
                *cell = glyph(x, row as f32 + 0.5 - ROWS as f32 / 2.);
            }
        }
    }

    fn cell(&mut self, column: i32, row: i32, glyph: u8) {
        if (0..COLUMNS as i32).contains(&column) && (0..ROWS as i32).contains(&row) {
            self.0[row as usize][column as usize] = glyph;
        }
    }

    /// Mark the cell at a position measured like in [`Grid::shade`].
    fn plot(&mut self, x: f32, y: f32, glyph: u8) {
        let column = x * LINE_HEIGHT / CELL_WIDTH + COLUMNS as f32 / 2.;
        let row = y + ROWS as f32 / 2.;
        self.cell(column.floor() as i32, row.floor() as i32, glyph);
    }
}

/// A repeatable value in `0..1`, so that scattered things need no stored state.
fn noise(seed: usize) -> f32 {
    let mixed = (seed as u32).wrapping_add(1).wrapping_mul(0x9e37_79b9);
    ((mixed ^ (mixed >> 15)).wrapping_mul(0x85eb_ca6b) >> 8) as f32 / (1 << 24) as f32
}

fn level(value: f32) -> u8 {
    const RAMP: &[u8] = b" .:-=+*#";
    RAMP[(value.clamp(0., 1.) * (RAMP.len() - 1) as f32).round() as usize]
}

/// Turn a point around the vertical axis, then tilt it towards the viewer.
fn turn([x, y, z]: [f32; 3], yaw: f32, pitch: f32) -> [f32; 3] {
    let (x, z) = (x * yaw.cos() + z * yaw.sin(), z * yaw.cos() - x * yaw.sin());
    let (y, z) = (
        y * pitch.cos() - z * pitch.sin(),
        y * pitch.sin() + z * pitch.cos(),
    );
    [x, y, z]
}

/// The grid of `pattern` after `time` seconds.
pub(super) fn frame(pattern: Pattern, time: f32) -> Vec<String> {
    let mut grid = Grid([[b' '; COLUMNS]; ROWS]);
    draw(&mut grid, pattern, time);
    grid.0
        .iter()
        .map(|line| line.iter().map(|&byte| byte as char).collect())
        .collect()
}

fn draw(grid: &mut Grid, pattern: Pattern, time: f32) {
    match pattern {
        Flower(petals, rings) => {
            let breath = 1. + 0.05 * (time * 1.3).sin();
            grid.shade(|x, y| {
                let (radius, angle) = (x.hypot(y), y.atan2(x));
                (0..rings)
                    .find(|&ring| {
                        let phase = time * 0.6 + ring as f32 * TAU / 16.;
                        let petal = (petals * (angle - phase * 0.4)).cos();
                        let target = (5. + ring as f32 * 1.9 + petal * 2.) * breath;
                        (radius - target).abs() < 0.5
                    })
                    .map_or(b' ', |ring| b".:+#"[ring])
            });
        }
        Spiral(arms, twist) => grid.shade(|x, y| {
            let radius = x.hypot(y);
            if radius > 13.5 {
                return b' ';
            }
            let wave = (arms * y.atan2(x) + radius * twist * arms.max(2.) - time * 2.).cos();
            level((wave - 0.55) * 2.2)
        }),
        Tunnel(sides, spin) => grid.shade(|x, y| {
            let sector = TAU / sides;
            let angle = (y.atan2(x) + time * spin).rem_euclid(sector) - sector / 2.;
            let edge = x.hypot(y) * angle.cos();
            if !(1.0..14.).contains(&edge) {
                return b' ';
            }
            let depth = (edge.ln() * 3.2 - time * 1.4).rem_euclid(1.);
            if depth < 0.28 {
                level(edge / 12.)
            } else {
                b' '
            }
        }),
        Ripple(drops) => grid.shade(|x, y| {
            let mut height = 0.;
            for drop in 0..drops {
                let around = drop as f32 * TAU / drops as f32;
                let spread = if drops == 1 { 0. } else { 7. };
                let distance = (x - spread * around.cos()).hypot(y - spread * around.sin());
                height += (distance * 1.5 - time * 3.).cos() / (1. + distance * 0.12);
            }
            if x.hypot(y * 1.2) > 16. {
                return b' ';
            }
            level((height / (drops as f32).sqrt() - 0.25) * 1.8)
        }),
        Orbit(a, b) => {
            for step in 0..700 {
                let angle = step as f32 / 700. * TAU;
                let x = 14. * (a * angle + time * 0.5).sin();
                let y = 12. * (b * angle).sin();
                let near = (angle - time * 1.5).rem_euclid(TAU) / TAU;
                grid.plot(x, y, b".:+#"[(near * 4.) as usize % 4]);
            }
        }
        Waves(count, frequency) => {
            for wave in 0..count {
                let phase = wave as f32 * 0.7;
                let base = (wave as f32 - (count - 1) as f32 / 2.) * 20. / count as f32;
                for column in 0..COLUMNS {
                    let at = column as f32 / COLUMNS as f32 * TAU * frequency;
                    let swell =
                        (at + time * 1.6 + phase).sin() * 2.6 + (at * 2.3 - time + phase).sin();
                    let row = (ROWS as f32 / 2. + base + swell).floor() as i32;
                    grid.cell(column as i32, row, b"~-=."[wave % 4]);
                }
            }
        }
        Rain(glyphs) => {
            let glyphs = glyphs.as_bytes();
            for column in (0..COLUMNS).step_by(2) {
                let length = 5 + (noise(column) * 9.) as usize;
                let cycle = (ROWS + length) as f32;
                let head = (time * (5. + noise(column + 99) * 7.) + noise(column + 7) * cycle)
                    .rem_euclid(cycle) as i32;
                for tail in 0..length {
                    let row = head - tail as i32;
                    let pick = column * 31 + row.max(0) as usize * 17;
                    let glyph = if tail > length * 2 / 3 {
                        b'.'
                    } else {
                        glyphs[(noise(pick) * glyphs.len() as f32) as usize]
                    };
                    grid.cell(column as i32, row, glyph);
                }
            }
        }
        Drift(speed) => {
            for flake in 0..90 {
                let pace = 0.5 + noise(flake + 300);
                let row =
                    (noise(flake) * ROWS as f32 + time * speed * pace).rem_euclid(ROWS as f32);
                let sway = (time + noise(flake + 600) * TAU).sin() * 1.5;
                let column = noise(flake + 900) * COLUMNS as f32 + sway;
                let glyphs: &[u8] = if speed > 0. { b".+*" } else { b".oO" };
                grid.cell(column.floor() as i32, row as i32, glyphs[flake % 3]);
            }
        }
        Stars => {
            for star in 0..120 {
                let depth = 1. - (time * 0.2 + noise(star)).rem_euclid(1.);
                let angle = noise(star + 500) * TAU;
                let reach = (1. + noise(star + 1000) * 3.) / depth.max(0.05);
                let glyph = if depth > 0.6 {
                    b'.'
                } else if depth > 0.3 {
                    b'+'
                } else {
                    b'*'
                };
                grid.plot(reach * angle.cos(), reach * angle.sin(), glyph);
            }
        }
        Plasma(scale) => grid.shade(|x, y| {
            if (x / 16.).powi(2) + (y / 13.).powi(2) > 1. {
                return b' ';
            }
            let (x, y) = (x * scale, y * scale);
            let value = (x * 0.35 + time).sin()
                + (y * 0.45 - time * 0.8).sin()
                + ((x + y) * 0.25 + time * 0.6).sin()
                + (x.hypot(y) * 0.5 - time).sin();
            level(value / 5. + 0.3)
        }),
        Donut => {
            // Nearest surface per cell wins.
            let mut depth = [[f32::MIN; COLUMNS]; ROWS];
            for ring in 0..80 {
                let theta = ring as f32 / 80. * TAU;
                for side in 0..36 {
                    let phi = side as f32 / 36. * TAU;
                    let around = 9. + 4. * phi.cos();
                    let point = [around * theta.cos(), 4. * phi.sin(), around * theta.sin()];
                    let normal = [phi.cos() * theta.cos(), phi.sin(), phi.cos() * theta.sin()];
                    let [x, y, z] = turn(point, time * 0.7, 0.9 + time * 0.35);
                    let [nx, ny, nz] = turn(normal, time * 0.7, 0.9 + time * 0.35);
                    let column = (x * LINE_HEIGHT / CELL_WIDTH + COLUMNS as f32 / 2.) as usize;
                    let row = (y + ROWS as f32 / 2.) as usize;
                    if column < COLUMNS && row < ROWS && z > depth[row][column] {
                        depth[row][column] = z;
                        grid.0[row][column] =
                            level((nz * 0.7 - ny * 0.6 + nx * 0.2) * 0.8 + 0.25).max(b'.');
                    }
                }
            }
        }
        Cube => {
            let corner = |index: usize| {
                let side = |bit: usize| if index & bit == 0 { -7. } else { 7. };
                turn([side(1), side(2), side(4)], time * 0.8, time * 0.5)
            };
            for from in 0..8 {
                for bit in [1, 2, 4] {
                    if from & bit != 0 {
                        continue;
                    }
                    let (a, b) = (corner(from), corner(from | bit));
                    for step in 0..=40 {
                        let t = step as f32 / 40.;
                        let near = a[2] + (b[2] - a[2]) * t > 0.;
                        grid.plot(
                            a[0] + (b[0] - a[0]) * t,
                            a[1] + (b[1] - a[1]) * t,
                            if near { b'#' } else { b':' },
                        );
                    }
                }
            }
        }
        Sphere => grid.shade(|x, y| {
            let (x, y) = (x / 12.5, y / 12.5);
            let flat = x * x + y * y;
            if flat > 1. {
                return b' ';
            }
            let z = (1. - flat).sqrt();
            let longitude = x.atan2(z) + time * 0.7;
            let latitude = y.asin();
            let meridian = (longitude * 6. / PI).rem_euclid(1.) < 0.14;
            let parallel = (latitude * 6. / PI).rem_euclid(1.) < 0.14;
            match (meridian || parallel, z > 0.55) {
                (true, true) => b'+',
                (true, false) => b':',
                _ => b' ',
            }
        }),
        Helix => {
            for row in 0..ROWS {
                let at = row as f32 * 0.42 + time * 2.;
                let (a, b) = (at.sin() * 9., -at.sin() * 9.);
                let y = row as f32 + 0.5 - ROWS as f32 / 2.;
                if row % 2 == 0 {
                    for step in 1..24 {
                        grid.plot(a + (b - a) * step as f32 / 24., y, b'-');
                    }
                }
                let front = at.cos() > 0.;
                grid.plot(a, y, if front { b'#' } else { b'o' });
                grid.plot(b, y, if front { b'o' } else { b'#' });
            }
        }
        Radar => grid.shade(|x, y| {
            let radius = x.hypot(y);
            if radius > 13.5 {
                return b' ';
            }
            let behind = (time * 1.6 - y.atan2(x)).rem_euclid(TAU);
            if behind < 1.4 {
                level(1. - behind / 1.4)
            } else if (radius % 4.5) < 0.5 {
                b'.'
            } else {
                b' '
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, PRESETS, ROWS, frame};
    use std::collections::HashSet;

    #[test]
    fn every_animation_draws_and_moves() {
        assert!(PRESETS.len() > 30);
        let keys: HashSet<_> = PRESETS.iter().map(|preset| preset.0).collect();
        assert_eq!(keys.len(), PRESETS.len());
        for &(key, _, pattern) in PRESETS {
            // The settings reader drops longer names.
            assert!(key.len() <= 40, "{key}");
            for step in 0..200 {
                let lines = frame(pattern, step as f32 * 0.37);
                assert_eq!(lines.len(), ROWS, "{key}");
                assert!(lines.iter().all(|line| line.len() == COLUMNS), "{key}");
                let inked = lines.concat().chars().filter(|c| *c != ' ').count();
                assert!(inked > 20, "{key} is almost empty at {step}: {inked}");
            }
            assert_ne!(frame(pattern, 1.), frame(pattern, 1.5), "{key}");
        }
    }

    /// `cargo test -p rakit-app print_animations -- --ignored --nocapture`
    #[test]
    #[ignore = "prints every animation for a visual check"]
    fn print_animations() {
        for &(_, name, pattern) in PRESETS {
            println!("== {name}\n{}", frame(pattern, 2.).join("\n"));
        }
    }
}
