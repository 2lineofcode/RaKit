//! Terminal background: the chosen photo, or an ASCII animation.
//!
//! An animation moves only in the active window.

mod ascii;
mod patterns;

use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use patterns::PRESETS;
use rakit_core::DataDir;
use rakit_core::i18n::t;
use std::path::PathBuf;

const SOURCE_BYTES: u64 = 20 * 1024 * 1024;
const JPEG_BYTES: u64 = 2 * 1024 * 1024;

/// Picker keys and names: the photo, every animation, then off.
pub fn choices() -> Vec<(&'static str, &'static str)> {
    std::iter::once(("custom", "Custom Image"))
        .chain(PRESETS.iter().map(|&(key, name, _)| (key, name)))
        .chain([("off", "Off")])
        .collect()
}

/// The background a stored value shows. Unknown values, such as removed motifs,
/// fall back to the first animation. The file is not rewritten.
pub fn resolve(stored: &str) -> &str {
    if matches!(stored, "custom" | "off") || PRESETS.iter().any(|preset| preset.0 == stored) {
        stored
    } else {
        PRESETS[0].0
    }
}

/// The layer behind the terminal, always respecting photo opacity, even in an empty pane.
pub fn layer(subtle: bool, cx: &mut App) -> Option<AnyElement> {
    let prefs = Prefs::get(cx);
    let settings = &prefs.settings;
    let background = resolve(&settings.background);
    if settings.background_opacity == 0 || background == "off" {
        return None;
    }
    let opacity = if subtle || background == "custom" {
        settings.background_opacity as f32 / 100.
    } else {
        1.
    };
    let art = if background == "custom" {
        img(photo(settings.background_image.as_deref()?)?)
            .object_fit(ObjectFit::Cover)
            .size_full()
            .into_any_element()
    } else {
        let &(_, _, pattern) = PRESETS.iter().find(|preset| preset.0 == background)?;
        ascii::Animation {
            pattern,
            color: prefs.theme.accent,
        }
        .into_any_element()
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .opacity(opacity)
            .flex()
            .flex_col()
            // The box decides the size; the picture's own ratio must not stretch it.
            .child(div().w_full().flex_1().min_h_0().child(art))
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

const FAILED: &str = "Unable to save the terminal background image.";

pub struct Photo {
    pub image: std::sync::Arc<Image>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy)]
pub struct Crop {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Photo {
    pub fn crop(&self, aspect: f32, [zoom, horizontal, vertical]: [f32; 3]) -> Crop {
        let scale = 100. / zoom;
        let width = ((self.width as f32).min(self.height as f32 * aspect) * scale).round() as u32;
        let height = ((self.height as f32).min(self.width as f32 / aspect) * scale).round() as u32;
        let width = width.max(1);
        let height = height.max(1);
        Crop {
            x: ((self.width as f32 - width as f32) * horizontal / 100.).round() as i32,
            y: ((self.height as f32 - height as f32) * vertical / 100.).round() as i32,
            width,
            height,
        }
    }
}

impl Crop {
    fn render(self, mut photo: image::DynamicImage, background: u32) -> image::DynamicImage {
        if self.width <= photo.width() && self.height <= photo.height() {
            return photo.crop(self.x as u32, self.y as u32, self.width, self.height);
        }
        // Bound the canvas before allocating padding at low zoom.
        let scale = (2048. / self.width.max(self.height) as f32).min(1.);
        let scaled = |n: u32| ((n as f32 * scale).round() as u32).max(1);
        let [_, r, g, b] = background.to_be_bytes();
        let mut canvas = image::RgbImage::from_pixel(
            scaled(self.width),
            scaled(self.height),
            image::Rgb([r, g, b]),
        );
        if scale < 1. {
            photo = photo.thumbnail_exact(scaled(photo.width()), scaled(photo.height()));
        }
        image::imageops::replace(
            &mut canvas,
            &photo.to_rgb8(),
            (-self.x as f32 * scale).round() as i64,
            (-self.y as f32 * scale).round() as i64,
        );
        image::DynamicImage::ImageRgb8(canvas)
    }
}

pub fn prepare(source: PathBuf) -> Result<Photo, &'static str> {
    let metadata = std::fs::metadata(&source).map_err(|_| FAILED)?;
    if !metadata.is_file() || metadata.len() > SOURCE_BYTES {
        return Err(t("Unable to read the image. Choose a file up to 20 MiB."));
    }
    let dir = tempfile::tempdir().map_err(|_| FAILED)?;
    let target = dir.path().join("preview.jpg");
    convert(&source, &target)?;
    let (width, height) = image::image_dimensions(&target).map_err(|_| FAILED)?;
    let bytes = std::fs::read(target).map_err(|_| FAILED)?;
    Ok(Photo {
        image: std::sync::Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)),
        width,
        height,
    })
}

pub fn save_crop(
    image: std::sync::Arc<Image>,
    crop: Crop,
    background: u32,
) -> Result<String, &'static str> {
    let data = DataDir::from_env().map_err(|_| FAILED)?;
    if !data.is_writable() {
        return Err("The RaKit profile is read-only until the port is validated.");
    }
    let photo = image::load_from_memory(&image.bytes).map_err(|_| FAILED)?;
    let cropped = crop.render(photo, background);
    let id = uuid::Uuid::new_v4().to_string();
    let target = data.root().join(format!("terminal-background-{id}.jpg"));
    std::fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    if let Err(error) = encode(cropped, &target) {
        let _ = std::fs::remove_file(target);
        return Err(error);
    }
    Ok(id)
}

#[cfg(target_os = "linux")]
fn convert(source: &std::path::Path, target: &std::path::Path) -> Result<(), &'static str> {
    use image::ImageReader;
    const INVALID: &str = "Choose a valid image within the supported size.";
    let mut reader = ImageReader::open(source)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|_| INVALID)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    encode(reader.decode().map_err(|_| INVALID)?, target)
}

fn encode(mut photo: image::DynamicImage, target: &std::path::Path) -> Result<(), &'static str> {
    use image::codecs::jpeg::JpegEncoder;
    const INVALID: &str = "Choose a valid image within the supported size.";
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
pub fn discard(id: String, cx: &App) {
    cx.background_executor()
        .spawn(async move { remove(&id) })
        .detach();
}

pub fn remove(id: &str) {
    if DataDir::from_env().is_ok_and(|data| data.is_writable())
        && let Some(path) = photo(id)
    {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::{JPEG_BYTES, convert, photo, resolve};

    #[test]
    fn crop_follows_the_selected_edge_and_zoom() {
        let photo = super::Photo {
            image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Jpeg, vec![])),
            width: 800,
            height: 1200,
        };
        let center = photo.crop(1.6, [100., 50., 50.]);
        assert_eq!(
            (center.x, center.y, center.width, center.height),
            (0, 350, 800, 500)
        );
        let bottom = photo.crop(1.6, [200., 100., 100.]);
        assert_eq!(
            (bottom.x, bottom.y, bottom.width, bottom.height),
            (400, 950, 400, 250)
        );
        let small = photo.crop(1.6, [25., 50., 50.]);
        assert_eq!(
            (small.x, small.y, small.width, small.height),
            (-1200, -400, 3200, 2000)
        );
        let result = small
            .render(image::DynamicImage::new_rgb8(800, 1200), 0x123456)
            .into_rgb8();
        assert_eq!(result.dimensions(), (2048, 1280));
        assert_eq!(result.get_pixel(0, 0).0, [18, 52, 86]);
        assert_eq!(result.get_pixel(1024, 640).0, [0, 0, 0]);
        let wide = super::Photo {
            width: 1200,
            height: 800,
            ..photo
        };
        let left = wide.crop(0.5, [100., 0., 50.]);
        assert_eq!((left.x, left.y, left.width, left.height), (0, 0, 400, 800));
    }

    #[test]
    fn removed_motifs_show_the_first_animation() {
        assert_eq!(resolve("tunnel"), "ascii-rosette");
        assert_eq!(resolve("ascii-donut"), "ascii-donut");
        assert_eq!(resolve("custom"), "custom");
        assert_eq!(resolve("off"), "off");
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
