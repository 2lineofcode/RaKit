//! SSH image attachment compression, ported from RaKit
//! src-tauri/src/ssh/sftp/terminal_images.rs.

use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, ImageResult};
use std::io::Cursor;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const BAD_IMAGE: &str = "Invalid SSH image attachment.";
const COMPRESS_FROM: usize = 512 * 1024;
const MAX_EDGE: u32 = 3072;

/// Recompresses one attachment and returns its resulting file extension.
pub(crate) fn image_bytes(bytes: Vec<u8>) -> Result<(&'static str, Vec<u8>), String> {
    if bytes.len() > MAX_BYTES {
        return Err(BAD_IMAGE.into());
    }
    let format = image::guess_format(&bytes).map_err(|_| BAD_IMAGE)?;
    let (extension, convert) = match format {
        ImageFormat::Png => ("png", false),
        ImageFormat::Jpeg => ("jpg", false),
        ImageFormat::Gif => return Ok(("gif", bytes)),
        ImageFormat::WebP => return Ok(("webp", bytes)),
        ImageFormat::Tiff | ImageFormat::Bmp | ImageFormat::Ico => ("png", true),
        _ => return Err(BAD_IMAGE.into()),
    };
    if convert || bytes.len() >= COMPRESS_FROM {
        match compress(&bytes, format) {
            Ok(Some(candidate))
                if candidate.len() <= MAX_BYTES && (convert || candidate.len() < bytes.len()) =>
            {
                return Ok((extension, candidate));
            }
            _ if convert => return Err(BAD_IMAGE.into()),
            _ => {}
        }
    }
    Ok((extension, bytes))
}

fn compress(bytes: &[u8], format: ImageFormat) -> ImageResult<Option<Vec<u8>>> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    if format == ImageFormat::Png {
        let decoder = image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits)?;
        if decoder.is_apng()? {
            return Ok(None);
        }
        return encode(decoder, format, bytes.len() >= COMPRESS_FROM).map(Some);
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    encode(reader.into_decoder()?, format, bytes.len() >= COMPRESS_FROM).map(Some)
}

fn encode(
    mut decoder: impl ImageDecoder,
    format: ImageFormat,
    resize: bool,
) -> ImageResult<Vec<u8>> {
    // Direct decoder use bypasses ImageReader::decode's allocation reservation.
    if decoder.total_bytes() > 64 * 1024 * 1024 {
        return Err(image::ImageError::Limits(
            image::error::LimitError::from_kind(image::error::LimitErrorKind::InsufficientMemory),
        ));
    }
    let orientation = decoder.orientation()?;
    let profile = decoder.icc_profile()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    if resize && image.width().max(image.height()) > MAX_EDGE {
        image = image.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::CatmullRom);
    }
    let mut bytes = Vec::new();
    if format == ImageFormat::Jpeg {
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88);
        if let Some(profile) = profile {
            encoder
                .set_icc_profile(profile)
                .map_err(image::ImageError::Unsupported)?;
        }
        encoder.encode_image(&image)?;
    } else {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let mut encoder = PngEncoder::new_with_quality(
            &mut bytes,
            CompressionType::Default,
            FilterType::Adaptive,
        );
        if let Some(profile) = profile {
            encoder
                .set_icc_profile(profile)
                .map_err(image::ImageError::Unsupported)?;
        }
        image.write_with_encoder(encoder)?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiff_clipboard_image_is_converted_to_png() {
        let mut tiff = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut tiff, image::ImageFormat::Tiff)
            .unwrap();
        let (code, bytes) = image_bytes(tiff.into_inner()).unwrap();
        assert_eq!(code, "png");
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::Png
        );
    }

    #[test]
    fn large_png_is_repacked_without_losing_pixels_or_transparency() {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let original = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            512,
            512,
            image::Rgba([25, 120, 225, 100]),
        ));
        let mut source = Vec::new();
        original
            .write_with_encoder(PngEncoder::new_with_quality(
                &mut source,
                CompressionType::Uncompressed,
                FilterType::NoFilter,
            ))
            .unwrap();
        assert!(source.len() >= COMPRESS_FROM);
        let source_size = source.len();
        let (code, bytes) = image_bytes(source).unwrap();
        assert_eq!(code, "png");
        assert!(bytes.len() < source_size);
        assert_eq!(
            image::load_from_memory(&bytes).unwrap().to_rgba8(),
            original.to_rgba8()
        );
        assert_eq!(image_bytes(bytes.clone()).unwrap().1, bytes);
    }

    #[test]
    fn oversized_compression_keeps_the_aspect_ratio() {
        let original = DynamicImage::new_rgb8(4096, 1024);
        let mut source = Cursor::new(Vec::new());
        original.write_to(&mut source, ImageFormat::Jpeg).unwrap();
        // Force a large valid file without depending on the source encoder's compression.
        let mut bytes = source.into_inner();
        bytes.resize(COMPRESS_FROM, 0);
        let (code, bytes) = image_bytes(bytes).unwrap();
        assert_eq!(code, "jpg");
        let decoded = image::load_from_memory(&bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (3072, 768));
    }
}
