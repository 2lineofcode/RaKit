//! Terminal background: RaKit's motifs drawn as still SVG, or the chosen photo.
//!
//! shortcut: motifs do not animate, which also keeps an idle terminal at rest.

mod presets;

use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use rakit_core::DataDir;
use rakit_core::i18n::t;
use std::{f64::consts::TAU, fmt::Write as _, path::PathBuf, sync::Arc};

const SOURCE_BYTES: u64 = 20 * 1024 * 1024;
const JPEG_BYTES: u64 = 2 * 1024 * 1024;

/// Motif keys and names in RaKit's picker order, plus the photo entry.
pub fn choices() -> Vec<(String, String)> {
    let text = include_str!("../assets/background-animations.json");
    // `serde_json` keeps object keys sorted, so read the file line by line for its order.
    let mut list: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let (key, name) = line.trim().trim_end_matches(',').split_once(':')?;
            let unquote = |part: &str| part.trim().trim_matches('"').to_owned();
            Some((unquote(key), unquote(name)))
        })
        .collect();
    list.push(("custom".into(), "Custom photo".into()));
    list
}

#[derive(Default)]
struct Cache(Option<((String, u32), Arc<Image>)>);

impl Global for Cache {}

/// The layer behind the terminal, using the configured opacity when content is shown.
pub fn layer(subtle: bool, cx: &mut App) -> Option<AnyElement> {
    let prefs = Prefs::get(cx);
    let settings = &prefs.settings;
    if settings.background_opacity == 0 || settings.background == "off" {
        return None;
    }
    let opacity = if subtle {
        settings.background_opacity as f32 / 100.
    } else {
        1.
    };
    let art = if settings.background == "custom" {
        img(photo(settings.background_image.as_deref()?)?).object_fit(ObjectFit::Cover)
    } else {
        let key = (settings.background.clone(), prefs.theme.accent);
        let cached = cx
            .try_global::<Cache>()
            .and_then(|cache| cache.0.as_ref())
            .filter(|(cached, _)| *cached == key)
            .map(|(_, image)| image.clone());
        let image = match cached {
            Some(image) => image,
            None => {
                let svg = motif(&key.0, key.1)?;
                let image = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
                // GPUI keeps the decoded pixels of every image until told otherwise.
                let previous = cx.try_global::<Cache>().and_then(|cache| cache.0.clone());
                if let Some((_, previous)) = previous {
                    previous.remove_asset(cx);
                }
                cx.set_global(Cache(Some((key, image.clone()))));
                image
            }
        };
        img(image).object_fit(ObjectFit::Contain)
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .opacity(opacity)
            .flex()
            .flex_col()
            // The box decides the size; the picture's own ratio must not stretch it.
            .child(art.w_full().flex_1().min_h_0())
            .into_any_element(),
    )
}

fn photo(id: &str) -> Option<PathBuf> {
    // The id becomes part of a file name, so only a UUID shape is accepted.
    if id.len() != 36 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    Some(
        DataDir::from_env()
            .ok()?
            .root()
            .join(format!("terminal-background-{id}.jpg")),
    )
}

/// Store a photo as a bounded JPEG and return its id. Blocking; isolated profiles only.
pub fn import(source: PathBuf) -> Result<String, &'static str> {
    const FAILED: &str = "Unable to save the terminal background image.";
    let data = DataDir::from_env().map_err(|_| FAILED)?;
    if !data.is_writable() {
        return Err("The RaKit profile is read-only until the port is validated.");
    }
    let metadata = std::fs::metadata(&source).map_err(|_| FAILED)?;
    if !metadata.is_file() || metadata.len() > SOURCE_BYTES {
        return Err(t("Unable to read the image. Choose a file up to 20 MiB."));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let target = data.root().join(format!("terminal-background-{id}.jpg"));
    std::fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    if let Err(error) = convert(&source, &target) {
        let _ = std::fs::remove_file(target);
        return Err(error);
    }
    Ok(id)
}

#[cfg(target_os = "linux")]
fn convert(source: &std::path::Path, target: &std::path::Path) -> Result<(), &'static str> {
    use image::{ImageReader, codecs::jpeg::JpegEncoder};
    const INVALID: &str = "Choose a valid image within the supported size.";
    let mut reader = ImageReader::open(source)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|_| INVALID)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut photo = reader.decode().map_err(|_| INVALID)?;
    for side in [2048, 1024, 512] {
        if photo.width().max(photo.height()) > side {
            photo = photo.thumbnail(side, side);
        }
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 80)
            .encode_image(&photo.to_rgb8())
            .map_err(|_| INVALID)?;
        if bytes.len() as u64 <= JPEG_BYTES {
            return std::fs::write(target, bytes)
                .map_err(|_| "Unable to save the terminal background image.");
        }
    }
    Err(INVALID)
}

#[cfg(target_os = "macos")]
/// Write a JPEG no larger than RaKit accepts, shrinking a detailed photo until it fits.
fn convert(source: &std::path::Path, target: &std::path::Path) -> Result<(), &'static str> {
    for side in ["2048", "1024", "512"] {
        let status = std::process::Command::new("/usr/bin/sips")
            .args([
                "-s",
                "format",
                "jpeg",
                "-s",
                "formatOptions",
                "80",
                "-Z",
                side,
            ])
            .arg(source)
            .arg("--out")
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|_| "Unable to save the terminal background image.")?;
        if !status.success() {
            break;
        }
        if std::fs::metadata(target).is_ok_and(|file| file.len() <= JPEG_BYTES) {
            return Ok(());
        }
    }
    Err("Choose a valid image within the supported size.")
}

/// Delete a stored photo that no setting refers to anymore.
pub fn discard(id: &str) {
    if DataDir::from_env().is_ok_and(|data| data.is_writable())
        && let Some(path) = photo(id)
    {
        let _ = std::fs::remove_file(path);
    }
}

fn path(svg: &mut String, d: &str, attributes: &str) {
    let _ = write!(svg, r#"<path d="{d}" {attributes}/>"#);
}

fn circle(svg: &mut String, x: f64, y: f64, r: f64, attributes: &str) {
    let _ = write!(
        svg,
        r#"<circle cx="{x:.1}" cy="{y:.1}" r="{r:.1}" {attributes}/>"#
    );
}

fn curve(steps: usize, closed: bool, point: impl Fn(f64) -> (f64, f64)) -> String {
    let mut d = String::new();
    for index in 0..=steps {
        let (x, y) = point(index as f64 / steps as f64);
        let command = if index == 0 { 'M' } else { 'L' };
        let _ = write!(d, "{command}{x:.1} {y:.1} ");
    }
    if closed {
        d.push('Z');
    }
    d
}

fn polar(angle: f64, radius: f64, aspect: f64) -> (f64, f64) {
    (
        300. + radius * angle.cos(),
        200. + radius * angle.sin() * aspect,
    )
}

fn pattern(svg: &mut String, family: &str, [a, b, c, d]: [f64; 4], solid: &str) {
    match family {
        "orbit" => {
            for layer in 0..d as usize {
                let layer = layer as f64;
                let phase = layer * std::f64::consts::PI / d + 0.18;
                let radius = 148. + layer * 10.;
                let line = curve(160, true, |progress| {
                    let angle = progress * TAU;
                    (
                        300. + radius * (angle * a + phase).sin(),
                        200. + radius * c * (angle * b).sin(),
                    )
                });
                path(svg, &line, &format!(r#"opacity="{}""#, 1. - layer * 0.15));
            }
        }
        "radial" => {
            for layer in 0..b as usize {
                let layer = layer as f64;
                let radius = 74. + layer * 16.;
                let line = curve(144, true, |progress| {
                    let angle = progress * TAU;
                    let wave = (angle * a + layer * d).cos();
                    polar(angle, radius + wave * c * 0.65, 0.85)
                });
                path(
                    svg,
                    &line,
                    &format!(r#"opacity="{}""#, 0.45 + layer / b * 0.55),
                );
            }
        }
        "polygon" => {
            for layer in 0..b as usize {
                let layer = layer as f64;
                let radius = 30. + layer * 145. / b;
                let line = curve(a as usize, true, |progress| {
                    polar(progress * TAU + layer * c - TAU / 4., radius, d)
                });
                path(svg, &line, "");
            }
        }
        "ribbon" => {
            for layer in 0..a as usize {
                let layer = layer as f64;
                let line = curve(72, false, |progress| {
                    let envelope = (progress * std::f64::consts::PI).sin();
                    (
                        40. + progress * 520.,
                        200. + (layer - (a - 1.) / 2.) * 11.
                            + envelope * c * (progress * TAU * b + d * layer).sin(),
                    )
                });
                path(
                    svg,
                    &line,
                    &format!(r#"opacity="{}""#, 0.4 + layer / a * 0.6),
                );
            }
        }
        "particles" => {
            let (arms, count, radius, twist) = (a as usize, b as usize, c, d);
            for index in 0..count {
                let progress = index as f64 / count as f64;
                let angle =
                    (index % arms) as f64 * TAU / arms as f64 + (index / arms) as f64 * TAU * twist;
                let (x, y) = polar(angle, 14. + radius * progress.sqrt(), 0.8);
                let size = 1.2 + (index % 5) as f64 * 0.52;
                let attributes = format!(r#"{solid} opacity="{}""#, 0.34 + progress * 0.66);
                circle(svg, x, y, size, &attributes);
            }
        }
        "mesh" => {
            for row in 0..a as usize {
                let row = row as f64;
                let line = curve(40, false, |progress| {
                    (
                        64. + progress * 472.,
                        60. + row * 280. / (a - 1.) + (progress * TAU * d + row * 0.55).sin() * c,
                    )
                });
                path(svg, &line, "");
            }
            for column in 0..b as usize {
                let column = column as f64;
                let line = curve(40, false, |progress| {
                    (
                        64. + column * 472. / (b - 1.)
                            + (progress * TAU * d + column * 0.52).sin() * c,
                        60. + progress * 280.,
                    )
                });
                path(svg, &line, r#"opacity="0.56""#);
            }
        }
        _ => {}
    }
}

fn wave(index: usize) -> String {
    let mut d = format!("M-300 {} ", 130 + index * 12);
    for step in 0..5 {
        let _ = write!(d, "q75 {} 150 0 ", if step % 2 == 1 { 70 } else { -70 });
    }
    d
}

fn star(index: usize) -> (f64, f64) {
    (
        (30 + index * 137 % 540) as f64,
        (25 + index * 83 % 350) as f64,
    )
}

fn motif(name: &str, accent: u32) -> Option<String> {
    let color = format!("#{accent:06x}");
    let solid = format!(r#"fill="{color}" stroke="none""#);
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="750" height="500" viewBox="0 0 600 400" fill="none" stroke="{color}" stroke-width="1" opacity="0.42">"#
    );
    let out = &mut svg;
    match name {
        "matrix" | "waves" => (0..12).for_each(|i| path(out, &wave(i), "")),
        "binary" | "hex" | "code" => {
            let glyphs: Vec<char> = match name {
                "binary" => "01001101",
                "hex" => "0123456789ABCDEF",
                _ => "λ∑{}[]()/=;:fn→|",
            }
            .chars()
            .collect();
            for column in 0..28 {
                let x = (column as f64 + 0.5) / 28. * 600.;
                let top = (column * 31 % 80) as f64 * 4. - 80.;
                for row in 0..18 + column % 15 {
                    let glyph = glyphs[(column * 7 + row * 11) % glyphs.len()];
                    let _ = write!(
                        out,
                        r#"<text x="{x:.0}" y="{:.0}" font-family="Menlo" font-size="12" {solid}>{glyph}</text>"#,
                        top + row as f64 * 18.
                    );
                }
            }
        }
        "wireframe" => {
            for i in 0..19 {
                let d = format!("M300 150 L{} 400 M0 {} H600", -600 + i * 100, 155 + i * i);
                path(out, &d, "");
            }
            circle(out, 300., 108., 38., "");
        }
        "tunnel" => {
            for i in 0..10 {
                let i = i as f64;
                let _ = write!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="18" opacity="{}" transform="rotate({} 300 200)"/>"#,
                    270. - 12. * i,
                    170. - 12. * i,
                    60. + 24. * i,
                    60. + 24. * i,
                    0.7 - i * 0.04,
                    i * 7.
                );
            }
        }
        "radar" => {
            for r in [45., 90., 135., 180.] {
                circle(out, 300., 200., r, r#"opacity="0.25""#);
            }
            path(out, "M120 200H480 M300 20V380", r#"opacity="0.25""#);
            let beam = format!(r#"fill="{color}" fill-opacity="0.12" stroke="none""#);
            path(out, "M300 200 L480 200 A180 180 0 0 0 427 73 Z", &beam);
            path(out, "M300 200H480", "");
            for (x, y) in (0..9).map(star) {
                circle(out, 210. + x / 3., 90. + y / 2., 3., "");
            }
        }
        "sonar" => {
            for i in 0..7 {
                let i = i as f64;
                let attributes = format!(r#"opacity="{}""#, 0.8 - i * 0.08);
                circle(out, 300., 200., 30. + i * 21., &attributes);
            }
            circle(out, 300., 200., 5., &solid);
        }
        "circuit" => {
            for i in 0..14 {
                let d = format!(
                    "M{} {} H{} l30 -30 h70",
                    if i % 2 == 1 { 600 } else { 0 },
                    25 + i * 26,
                    140 + i * 17
                );
                path(out, &d, r#"stroke-dasharray="18 10 4 10""#);
                circle(out, (240 + i * 17) as f64, (-5 + i * 26) as f64, 3., "");
            }
        }
        "constellation" => {
            for i in 0..24 {
                let ((x, y), (to_x, to_y)) = (star(i), star((i + 5) % 24));
                path(
                    out,
                    &format!("M{x} {y} L{to_x} {to_y}"),
                    r#"opacity="0.25""#,
                );
                circle(out, x, y, (i % 3 + 1) as f64, &solid);
            }
        }
        "meteor" => {
            for i in 0..16i32 {
                let d = format!("M{} {} l-50 65", i * 83 % 700 - 70, i * 59 % 400 - 100);
                path(out, &d, "");
            }
        }
        "hyperspace" => {
            for i in 0..40 {
                let angle = i as f64 * TAU / 40.;
                let (x, y) = polar(angle, 70., 1.);
                let (to_x, to_y) = polar(angle, 110., 1.);
                path(out, &format!("M{x:.1} {y:.1} L{to_x:.1} {to_y:.1}"), "");
            }
        }
        "equalizer" => {
            for i in 0..40 {
                let height = 20 + i * 37 % 110;
                let _ = write!(
                    out,
                    r#"<rect x="{}" y="{}" width="6" height="{}" rx="3"/>"#,
                    25 + i * 14,
                    200 - height,
                    height * 2
                );
            }
        }
        "terrain" => {
            for i in 0..22 {
                let i = i as f64;
                let line = curve(30, false, |progress| {
                    let j = progress * 30.;
                    (
                        j * 20.,
                        190. + i * 9.
                            - (j * 0.27 + i * 0.14).sin() * 45.
                            - (j * 0.5 - i * 0.1).cos() * 25.,
                    )
                });
                path(out, &line, "");
            }
        }
        "atom" => {
            for angle in [0, 60, 120] {
                let _ = write!(
                    out,
                    r#"<g transform="rotate({angle} 300 200)"><ellipse cx="300" cy="200" rx="140" ry="48"/><circle cx="440" cy="200" r="5" {solid}/></g>"#
                );
            }
            circle(out, 300., 200., 12., &solid);
        }
        "dna" => {
            for i in 0..24 {
                let x = 300. + (i as f64 * 0.45).sin() * 90.;
                let y = (20 + i * 16) as f64;
                path(out, &format!("M{x:.1} {y} H{:.1}", 600. - x), "");
                circle(out, x, y, 4., &solid);
                circle(out, 600. - x, y, 4., &solid);
            }
        }
        "cube" => {
            path(
                out,
                "M200 110H350V260H200Z M250 60H400V210H250Z M200 110L250 60 M350 110L400 60 M350 260L400 210 M200 260L250 210",
                "",
            );
            for i in 0..5 {
                let d = format!("M{} 110v150 M200 {}H350", 210 + i * 28, 120 + i * 28);
                path(out, &d, r#"stroke-dasharray="18 10 4 10""#);
            }
        }
        "orbits" => {
            for i in 0..6 {
                let _ = write!(
                    out,
                    r#"<ellipse cx="300" cy="200" rx="{}" ry="{}" transform="rotate({} 300 200)"/>"#,
                    50 + i * 23,
                    25 + i * 17,
                    i * 30
                );
                circle(out, (350 + i * 23) as f64, 200., (3 + i % 3) as f64, &solid);
            }
            circle(out, 300., 200., 7., &solid);
        }
        "aurora" => {
            for i in 0..3 {
                let line = curve(60, false, |progress| {
                    (
                        progress * 600.,
                        130. + i as f64 * 60. + (progress * TAU + i as f64 * 1.7).sin() * 45.,
                    )
                });
                path(out, &line, r#"stroke-width="28" opacity="0.35""#);
            }
        }
        "starfield" => {
            for i in 0..36 {
                let attributes = format!(r#"{solid} opacity="{}""#, 0.2 + (i % 5) as f64 * 0.13);
                let x = ((i * 37 + 11) % 100) as f64 * 6.;
                let y = ((i * 61 + 7) % 100) as f64 * 4.;
                circle(out, x, y, 1.5, &attributes);
            }
        }
        _ => {
            let (_, family, parameters) = presets::PRESETS.iter().find(|row| row.0 == name)?;
            pattern(out, family, *parameters, &solid);
        }
    }
    svg.push_str("</svg>");
    Some(svg)
}

#[cfg(test)]
mod tests {
    use super::{JPEG_BYTES, choices, convert, motif, photo};

    #[test]
    fn every_motif_in_the_picker_draws() {
        let motifs: Vec<_> = choices()
            .into_iter()
            .filter(|(key, _)| key != "custom" && key != "off")
            .collect();
        assert_eq!(motifs.len(), 81);
        for (key, _) in motifs {
            assert!(motif(&key, 0x79a9ff).is_some(), "{key}");
        }
    }

    #[test]
    fn photo_ids_cannot_name_other_files() {
        for id in ["", "../settings", "/etc/passwd"] {
            assert!(photo(id).is_none(), "{id}");
        }
    }

    #[test]
    fn detailed_photos_are_reduced_to_the_stored_limit() {
        let dir = tempfile::tempdir().unwrap();
        // An uncompressed BMP of noise, which JPEG cannot shrink much.
        let side = 2048u32;
        let pixels = side * side * 3;
        let mut bytes = b"BM".to_vec();
        for value in [54 + pixels, 0, 54, 40, side, side] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([1, 0, 24, 0]);
        bytes.resize(54, 0);
        let mut random = 123456789u32;
        bytes.extend((0..pixels).map(|_| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as u8
        }));
        let source = dir.path().join("noise.bmp");
        let target = dir.path().join("noise.jpg");
        std::fs::write(&source, bytes).unwrap();
        convert(&source, &target).unwrap();
        assert!(std::fs::metadata(&target).unwrap().len() <= JPEG_BYTES);
        std::fs::write(&source, b"not an image").unwrap();
        assert!(convert(&source, &dir.path().join("bad.jpg")).is_err());
    }
}
