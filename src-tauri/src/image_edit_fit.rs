//! Fits image edit sources to the IMAGE BRIDGE's limits right before
//! the upload.
//!
//! Both platforms (cloud-api `/v1/images/edits`, enterprise-api
//! `/v1/desktop/images/edits`) forward the images as base64 data to the
//! image bridge, and the bridge's limits are the binding ones
//! (`platform/devops` `cloudflare/nan-images-bridge/src/index.js`):
//!
//! - `MAX_EDIT_IMAGE_BYTES = 4 * 1024 * 1024`: decoded bytes per data image;
//! - `MAX_EDIT_BODY_BYTES = 18 * 1024 * 1024`: the whole JSON body.
//!
//! A normal phone photo (4 to 20 MB) is over the first. Instead of refusing
//! it, the core shrinks the in-memory copy: a source above
//! [`IMAGE_BUDGET_BYTES`] is decoded (EXIF orientation applied), scaled down
//! so its long side is at most 2048 px (then 1536, then 1024 if still too
//! big; never up) and re-encoded: JPEG quality [`PHOTO_JPEG_QUALITY`] for a
//! photo; the region tools' marked copy stays PNG when that fits, else JPEG
//! quality [`MARKED_JPEG_QUALITY`] so the magenta marks stay crisp. If the
//! base64 of all sources together is still over [`BODY_BUDGET_BASE64_BYTES`],
//! the largest one goes down another step. A source already within budget
//! is sent byte for byte; the files on disk are never touched.
//!
//! Privacy: nothing here logs; the bytes never leave memory.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder as _, ImageEncoder as _};

use crate::image_edit::{EditErrorKind, EditSource, ImageFormat};

/// Bridge `MAX_EDIT_IMAGE_BYTES`: decoded bytes per data image. The budgets
/// below are derived from these two (pinned by a test).
pub const BRIDGE_MAX_EDIT_IMAGE_BYTES: u64 = 4 * 1024 * 1024;

/// Bridge `MAX_EDIT_BODY_BYTES`: the raw JSON request body.
pub const BRIDGE_MAX_EDIT_BODY_BYTES: u64 = 18 * 1024 * 1024;

/// Bridge `MAX_EDIT_TOTAL_IMAGE_BYTES`: decoded bytes summed across ALL the
/// images of one request (the marked copy included).
pub const BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES: u64 = 12 * 1024 * 1024;

/// Per-image budget: 3.5 MiB, half a MiB of margin under the bridge's cap.
pub const IMAGE_BUDGET_BYTES: u64 = 7 * 1024 * 1024 / 2;

/// Budget for the base64 of all sources together: 15 MiB. The rest of the
/// bridge's 18 MiB body is the instruction (2000 UTF-16 units, at most
/// ~6 KB of UTF-8, JSON-escaped), the `data:image/...;base64,` prefixes and
/// the JSON framing, all far below the 3 MiB left. An edit carries up to six
/// images (five of the user's plus the marked copy,
/// [`crate::image_edit::MAX_EDIT_REQUEST_IMAGES`]); when their base64 is over
/// this budget, the largest ones go down another long-side step until it
/// fits, so six phone photos still make one valid request. The budget
/// counts EVERY source sent, the region tools' marked copy included. 15 MiB
/// of base64 is at most 11.25 MiB decoded, under the bridge's 12 MiB total
/// ([`BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES`]).
pub const BODY_BUDGET_BASE64_BYTES: u64 = 15 * 1024 * 1024;

/// The most decoded bytes the body budget lets through: base64 carries 3
/// bytes per 4 characters (padding only lowers it).
pub const BODY_BUDGET_DECODED_BYTES: u64 = BODY_BUDGET_BASE64_BYTES / 4 * 3;

// The budgets stay under the bridge's limits (checked at compile time).
const _: () = assert!(IMAGE_BUDGET_BYTES < BRIDGE_MAX_EDIT_IMAGE_BYTES);
const _: () = assert!(3 * IMAGE_BUDGET_BYTES.div_ceil(3) * 4 <= BODY_BUDGET_BASE64_BYTES);
const _: () = assert!(BODY_BUDGET_BASE64_BYTES + 1024 * 1024 < BRIDGE_MAX_EDIT_BODY_BYTES);
const _: () = assert!(BODY_BUDGET_DECODED_BYTES <= BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES);

/// Long-side steps (px) a source is scaled down to, in order.
pub const LONG_SIDES: [u32; 3] = [2048, 1536, 1024];

/// JPEG quality of a re-encoded photo.
pub const PHOTO_JPEG_QUALITY: u8 = 88;

/// JPEG quality of a marked copy that does not fit as PNG.
pub const MARKED_JPEG_QUALITY: u8 = 92;

/// Length of the standard (padded) base64 of `bytes` bytes.
pub fn base64_len(bytes: u64) -> u64 {
    bytes.div_ceil(3) * 4
}

/// [`fit_sources`] with the bridge budgets. `marked_index` is the position
/// of the region tools' marked copy in `sources`, if any.
pub fn fit_for_bridge(
    sources: Vec<EditSource>,
    marked_index: Option<usize>,
) -> Result<Vec<EditSource>, EditErrorKind> {
    fit_sources(
        sources,
        marked_index,
        IMAGE_BUDGET_BYTES,
        BODY_BUDGET_BASE64_BYTES,
    )
}

/// Make every source at most `image_budget` bytes and the base64 of all of
/// them at most `body_budget`, shrinking only what does not fit (see the
/// module docs). An image that cannot be decoded when it must be shrunk is
/// `unsupported_image`; one that does not fit even at the smallest step is
/// `image_too_large`.
pub fn fit_sources(
    sources: Vec<EditSource>,
    marked_index: Option<usize>,
    image_budget: u64,
    body_budget: u64,
) -> Result<Vec<EditSource>, EditErrorKind> {
    let mut out = sources.clone();
    // The step each output was encoded at (None: the original bytes).
    let mut steps: Vec<Option<usize>> = vec![None; sources.len()];
    for (index, source) in sources.iter().enumerate() {
        if source.bytes.len() as u64 > image_budget {
            let marked = marked_index == Some(index);
            let (step, shrunk) = shrink(source, marked, 0, image_budget)?;
            out[index] = shrunk;
            steps[index] = Some(step);
        }
    }
    loop {
        let total: u64 = out
            .iter()
            .map(|source| base64_len(source.bytes.len() as u64))
            .sum();
        if total <= body_budget {
            return Ok(out);
        }
        // The largest source that can still go down a step.
        let next = out
            .iter()
            .enumerate()
            .filter(|(index, _)| steps[*index].map_or(0, |step| step + 1) < LONG_SIDES.len())
            .max_by_key(|(_, source)| source.bytes.len())
            .map(|(index, _)| index);
        let Some(index) = next else {
            return Err(EditErrorKind::ImageTooLarge);
        };
        let from = steps[index].map_or(0, |step| step + 1);
        // Only a strictly smaller encoding helps the body.
        let limit = image_budget.min((out[index].bytes.len() as u64).saturating_sub(1));
        let marked = marked_index == Some(index);
        match shrink(&sources[index], marked, from, limit) {
            Ok((step, shrunk)) => {
                out[index] = shrunk;
                steps[index] = Some(step);
            }
            // Nothing smaller at any remaining step: mark it exhausted.
            Err(EditErrorKind::ImageTooLarge) => steps[index] = Some(LONG_SIDES.len() - 1),
            Err(kind) => return Err(kind),
        }
    }
}

/// Decode `source` once and encode it at the first step from `from` whose
/// result is at most `limit` bytes. Returns that step and the result.
fn shrink(
    source: &EditSource,
    marked: bool,
    from: usize,
    limit: u64,
) -> Result<(usize, EditSource), EditErrorKind> {
    // Shares the attachments' decode semaphore (memory: at most two
    // full-size images decoded at once, app-wide).
    let _permit = crate::attachments::DecodePermit::acquire();
    let (image, orientation) = decode(source)?;
    for (step, &long_side) in LONG_SIDES.iter().enumerate().skip(from) {
        let encoded = encode_at(&image, orientation, long_side, marked, limit)?;
        if encoded.bytes.len() as u64 <= limit {
            return Ok((step, encoded));
        }
    }
    Err(EditErrorKind::ImageTooLarge)
}

fn codec_format(format: ImageFormat) -> image::ImageFormat {
    match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Webp => image::ImageFormat::WebP,
    }
}

/// Header-only check that an image can be decoded for the shrink: at most
/// the attachments' pixel cap ([`crate::attachments::MAX_DECODED_PIXELS`],
/// 50 MP), else `image_too_many_pixels`. Run when a file is picked or
/// staged, so the user learns it before writing an instruction. A header
/// the decoder cannot read is let through here (the magic bytes already
/// matched): a small one is sent as is, and one that must be shrunk is
/// `unsupported_image` at upload.
pub fn check_dimensions(bytes: &[u8], format: ImageFormat) -> Result<(), EditErrorKind> {
    let Ok((width, height)) =
        image::ImageReader::with_format(Cursor::new(bytes), codec_format(format)).into_dimensions()
    else {
        return Ok(());
    };
    if u64::from(width) * u64::from(height) > crate::attachments::MAX_DECODED_PIXELS {
        return Err(EditErrorKind::ImageTooManyPixels);
    }
    Ok(())
}

/// Decode with the attachments' pixel cap (a decompression bomb is refused
/// before it is expanded) and read the EXIF orientation. The orientation is
/// applied AFTER scaling ([`encode_at`]), so no second full-size copy is
/// made; the shrunk copy (which carries no EXIF) looks the way the photo is
/// shown.
fn decode(
    source: &EditSource,
) -> Result<(DynamicImage, image::metadata::Orientation), EditErrorKind> {
    let max_pixels = crate::attachments::MAX_DECODED_PIXELS;
    let mut reader =
        image::ImageReader::with_format(Cursor::new(&source.bytes), codec_format(source.format));
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(max_pixels * 4);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|_| EditErrorKind::UnsupportedImage)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(EditErrorKind::ImageTooManyPixels);
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let image = DynamicImage::from_decoder(decoder).map_err(|_| EditErrorKind::UnsupportedImage)?;
    Ok((image, orientation))
}

/// Scale `image` so its long side is at most `long_side` (never up), then
/// apply `orientation` to that small copy (a rotation keeps the long side),
/// and encode it: a marked copy as PNG when that is within `limit`,
/// otherwise (and always for a photo) as JPEG.
fn encode_at(
    image: &DynamicImage,
    orientation: image::metadata::Orientation,
    long_side: u32,
    marked: bool,
    limit: u64,
) -> Result<EditSource, EditErrorKind> {
    let mut oriented = if image.width().max(image.height()) > long_side {
        image.resize(long_side, long_side, image::imageops::FilterType::Lanczos3)
    } else {
        // Already at most `long_side` px: this copy is small.
        image.clone()
    };
    oriented.apply_orientation(orientation);
    let image = &oriented;
    if marked {
        let rgba = image.to_rgba8();
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|_| EditErrorKind::Protocol)?;
        if png.len() as u64 <= limit {
            return Ok(EditSource {
                bytes: png,
                format: ImageFormat::Png,
            });
        }
    }
    let quality = if marked {
        MARKED_JPEG_QUALITY
    } else {
        PHOTO_JPEG_QUALITY
    };
    let rgb = flatten_on_white(image);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
        .encode_image(&rgb)
        .map_err(|_| EditErrorKind::Protocol)?;
    Ok(EditSource {
        bytes: jpeg,
        format: ImageFormat::Jpeg,
    })
}

/// JPEG has no alpha: transparent pixels become white, not black.
fn flatten_on_white(image: &DynamicImage) -> image::RgbImage {
    if !image.color().has_alpha() {
        return image.to_rgb8();
    }
    let rgba = image.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, px) in rgba.enumerate_pixels() {
        let alpha = u16::from(px[3]);
        let blend = |c: u8| ((u16::from(c) * alpha + 255 * (255 - alpha)) / 255) as u8;
        rgb.put_pixel(x, y, image::Rgb([blend(px[0]), blend(px[1]), blend(px[2])]));
    }
    rgb
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    /// Deterministic noise (xorshift): photos that do not compress well.
    struct Noise(u64);
    impl Noise {
        fn next(&mut self) -> u8 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 24) as u8
        }
    }

    /// A gradient with noise, `width` x `height`.
    fn photo(width: u32, height: u32, amplitude: u8, seed: u64) -> image::RgbImage {
        let mut noise = Noise(seed | 1);
        image::RgbImage::from_fn(width, height, |x, y| {
            let mut channel = |base: u32| {
                let jitter = noise.next() % amplitude.max(1);
                ((base % 256) as u8).wrapping_add(jitter)
            };
            image::Rgb([
                channel(x * 255 / width),
                channel(y * 255 / height),
                channel((x + y) / 8),
            ])
        })
    }

    fn jpeg_of(image: &image::RgbImage, quality: u8, exif: Option<Vec<u8>>) -> EditSource {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality);
        if let Some(exif) = exif {
            encoder.set_exif_metadata(exif).expect("exif");
        }
        encoder.encode_image(image).expect("jpeg");
        EditSource {
            bytes,
            format: ImageFormat::Jpeg,
        }
    }

    fn png_of(image: &image::RgbaImage) -> EditSource {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )
            .expect("png");
        EditSource {
            bytes,
            format: ImageFormat::Png,
        }
    }

    fn dims(source: &EditSource) -> (u32, u32) {
        let image = image::load_from_memory(&source.bytes).expect("decodes");
        (image.width(), image.height())
    }

    /// A 4000x3000 phone-like JPEG well over the bridge's 4 MiB.
    fn phone_photo(seed: u64) -> EditSource {
        let source = jpeg_of(&photo(4000, 3000, 64, seed), 95, None);
        let len = source.bytes.len() as u64;
        assert!(len > 5 * MIB, "fixture is a large photo: {len}");
        source
    }

    #[test]
    fn budgets_sit_under_the_bridge_limits() {
        // nan-images-bridge/src/index.js: MAX_EDIT_IMAGE_BYTES, MAX_EDIT_BODY_BYTES.
        assert_eq!(BRIDGE_MAX_EDIT_IMAGE_BYTES, 4 * MIB);
        assert_eq!(BRIDGE_MAX_EDIT_BODY_BYTES, 18 * MIB);
        assert_eq!(IMAGE_BUDGET_BYTES, 3 * MIB + MIB / 2);
        // Pinned on purpose: the 6-image deploy keeps the bridge's 18 MiB
        // body cap and adds a 12 MiB cap on the decoded bytes of all images
        // together. 15 MiB of base64 (11.25 MiB decoded) fits both, before
        // and after that deploy, so a desktop release does not depend on the
        // deploy order; six photos still fit by shrinking
        // (six_large_photos_fit_the_body_budget).
        assert_eq!(BODY_BUDGET_BASE64_BYTES, 15 * MIB);
        assert_eq!(BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES, 12 * MIB);
        assert_eq!(BODY_BUDGET_DECODED_BYTES, 11 * MIB + MIB / 4);
        const { assert!(BODY_BUDGET_DECODED_BYTES <= BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES) };
        // Any sources whose summed base64 fits the budget decode to at
        // most that (per-source padding only adds characters).
        for len in [0u64, 1, 2, 3, 4, 5, 4 * MIB - 1] {
            assert!(len <= base64_len(len) / 4 * 3);
        }
        // Three images at the per-image budget fit the body budget...
        assert!(3 * base64_len(IMAGE_BUDGET_BYTES) <= BODY_BUDGET_BASE64_BYTES);
        // ...and the body budget leaves room for the instruction, the data:
        // prefixes and the JSON framing under the bridge's body cap.
        let framing = 2000 * 6 + 3 * "{\"data\":\"data:image/jpeg;base64,\"},".len() as u64 + 256;
        assert!(BODY_BUDGET_BASE64_BYTES + framing < BRIDGE_MAX_EDIT_BODY_BYTES);
        assert_eq!(base64_len(0), 0);
        assert_eq!(base64_len(1), 4);
        assert_eq!(base64_len(3), 4);
        assert_eq!(base64_len(4), 8);
    }

    #[test]
    fn a_large_phone_photo_is_shrunk_under_the_budget_with_its_aspect() {
        let original = phone_photo(7);
        let fitted = fit_for_bridge(vec![original.clone()], None).expect("fits");
        let out = &fitted[0];
        assert!(out.bytes.len() as u64 <= IMAGE_BUDGET_BYTES);
        assert_eq!(out.format, ImageFormat::Jpeg);
        let (width, height) = dims(out);
        assert!(width.max(height) <= 2048, "{width}x{height}");
        // 4:3 kept (within a pixel of rounding).
        assert!(
            (i64::from(width) * 3 - i64::from(height) * 4).abs() <= 4,
            "{width}x{height}"
        );
        assert_eq!(dims(&original), (4000, 3000), "the input is untouched");
    }

    #[test]
    fn three_large_photos_fit_the_body_budget() {
        let sources = vec![phone_photo(1), phone_photo(2), phone_photo(3)];
        let fitted = fit_for_bridge(sources, None).expect("fits");
        assert_eq!(fitted.len(), 3);
        let total: u64 = fitted
            .iter()
            .map(|source| {
                assert!(source.bytes.len() as u64 <= IMAGE_BUDGET_BYTES);
                base64_len(source.bytes.len() as u64)
            })
            .sum();
        assert!(total <= BODY_BUDGET_BASE64_BYTES, "{total}");
        assert!(total < BRIDGE_MAX_EDIT_BODY_BYTES);
        // The bridge's total cap counts decoded bytes of every image, the
        // marked copy (index 1) included.
        let decoded: u64 = fitted.iter().map(|source| source.bytes.len() as u64).sum();
        assert!(decoded <= BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES, "{decoded}");
        assert!(fitted[1].bytes.len() as u64 <= BRIDGE_MAX_EDIT_IMAGE_BYTES);
    }

    #[test]
    fn the_marked_copy_counts_inside_the_total_budget() {
        // Five photos within the per-image budget plus a large marked copy:
        // the copy is shrunk like any source, and the total (copy included)
        // stays under the body budget and the bridge's decoded total.
        let mut sources: Vec<EditSource> = (0..5u64)
            .map(|seed| jpeg_of(&photo(1800, 1350, 64, seed + 41), 95, None))
            .collect();
        let marked = jpeg_of(&photo(4000, 3000, 64, 47), 95, None);
        sources.insert(1, marked.clone());
        let fitted = fit_for_bridge(sources, Some(1)).expect("fits");
        let base64: u64 = fitted
            .iter()
            .map(|s| base64_len(s.bytes.len() as u64))
            .sum();
        let decoded: u64 = fitted.iter().map(|s| s.bytes.len() as u64).sum();
        assert!(base64 <= BODY_BUDGET_BASE64_BYTES, "{base64}");
        assert!(decoded <= BRIDGE_MAX_EDIT_TOTAL_IMAGE_BYTES, "{decoded}");
        assert!(
            fitted[1].bytes.len() < marked.bytes.len(),
            "the marked copy was shrunk too"
        );
    }

    #[test]
    fn six_large_photos_fit_the_body_budget() {
        // Five user images plus a marked copy: the most one edit carries.
        let count = crate::image_edit::MAX_EDIT_REQUEST_IMAGES;
        assert_eq!(count, 6);
        let sources: Vec<EditSource> = (0..count as u64)
            .map(|seed| phone_photo(seed + 21))
            .collect();
        let fitted = fit_for_bridge(sources, Some(1)).expect("fits");
        assert_eq!(fitted.len(), count);
        let total: u64 = fitted
            .iter()
            .map(|source| {
                assert!(source.bytes.len() as u64 <= IMAGE_BUDGET_BYTES);
                base64_len(source.bytes.len() as u64)
            })
            .sum();
        assert!(total <= BODY_BUDGET_BASE64_BYTES, "{total}");
        assert!(total < BRIDGE_MAX_EDIT_BODY_BYTES);
    }

    #[test]
    fn the_body_budget_shrinks_the_largest_source_further() {
        // Each source is within a (generous) per-image budget, but together
        // they are over a tight body budget.
        let sources = vec![
            jpeg_of(&photo(1800, 1200, 64, 11), 95, None),
            jpeg_of(&photo(900, 600, 64, 12), 95, None),
        ];
        let before: u64 = sources
            .iter()
            .map(|s| base64_len(s.bytes.len() as u64))
            .sum();
        let body = before * 2 / 3;
        let fitted = fit_sources(sources.clone(), None, 64 * MIB, body).expect("fits");
        let after: u64 = fitted
            .iter()
            .map(|s| base64_len(s.bytes.len() as u64))
            .sum();
        assert!(after <= body, "{after} > {body}");
        // An impossible body budget is a specific error, never a silent send.
        assert_eq!(
            fit_sources(sources, None, 64 * MIB, 16).map(|_| ()),
            Err(EditErrorKind::ImageTooLarge)
        );
    }

    #[test]
    fn a_small_image_is_sent_byte_for_byte() {
        let small = jpeg_of(&photo(640, 480, 32, 5), 90, None);
        let marked = png_of(&image::RgbaImage::from_pixel(
            64,
            64,
            image::Rgba([255, 0, 255, 255]),
        ));
        let fitted = fit_for_bridge(vec![small.clone(), marked.clone()], Some(1)).expect("fits");
        assert_eq!(fitted, vec![small, marked]);
    }

    #[test]
    fn a_shrunk_marked_copy_stays_png_when_that_fits() {
        // 3000x100 of noise: over a 700 KB budget as PNG at full size,
        // within it once the long side is 2048.
        let mut noise = Noise(9);
        let wide = image::RgbaImage::from_fn(3000, 100, |_, _| {
            image::Rgba([noise.next(), noise.next(), noise.next(), 255])
        });
        let marked = png_of(&wide);
        let budget = 700 * 1024;
        assert!(marked.bytes.len() as u64 > budget);
        let fitted = fit_sources(vec![marked], Some(0), budget, u64::MAX).expect("fits");
        assert_eq!(fitted[0].format, ImageFormat::Png);
        assert!(fitted[0].bytes.len() as u64 <= budget);
        assert_eq!(dims(&fitted[0]).0, 2048);
    }

    #[test]
    fn a_marked_copy_that_does_not_fit_as_png_becomes_jpeg_and_a_photo_is_always_jpeg() {
        // A photo-like square: JPEG is far smaller than PNG for it.
        let square = image::DynamicImage::ImageRgb8(photo(300, 300, 16, 3)).to_rgba8();
        let marked = png_of(&square);
        let budget = marked.bytes.len() as u64 / 2;
        let fitted =
            fit_sources(vec![marked.clone(), marked], Some(0), budget, u64::MAX).expect("fits");
        assert_eq!(
            fitted[0].format,
            ImageFormat::Jpeg,
            "marked copy, PNG too big"
        );
        assert_eq!(fitted[1].format, ImageFormat::Jpeg, "a photo source");
        // Never upscaled: still 300x300.
        assert_eq!(dims(&fitted[0]), (300, 300));
        assert_eq!(dims(&fitted[1]), (300, 300));
    }

    /// A little-endian TIFF/Exif chunk with only `Orientation = value`.
    fn exif_orientation(value: u16) -> Vec<u8> {
        let mut chunk = b"II*\0".to_vec();
        chunk.extend_from_slice(&8u32.to_le_bytes());
        chunk.extend_from_slice(&1u16.to_le_bytes());
        chunk.extend_from_slice(&0x0112u16.to_le_bytes());
        chunk.extend_from_slice(&3u16.to_le_bytes());
        chunk.extend_from_slice(&1u32.to_le_bytes());
        chunk.extend_from_slice(&value.to_le_bytes());
        chunk.extend_from_slice(&0u16.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk
    }

    #[test]
    fn the_exif_orientation_is_applied_when_shrinking() {
        // A landscape sensor image tagged "rotate 90° clockwise" (6) is a
        // portrait photo: the shrunk copy (no EXIF) must be portrait.
        let rotated = jpeg_of(&photo(3000, 1000, 32, 21), 92, Some(exif_orientation(6)));
        let budget = rotated.bytes.len() as u64 - 1;
        let fitted = fit_sources(vec![rotated], None, budget, u64::MAX).expect("fits");
        let (width, height) = dims(&fitted[0]);
        assert!(height > width, "{width}x{height}");
        assert_eq!(height, 2048);
    }

    /// A PNG whose header claims `width` x `height` (no pixel data): enough
    /// for a header-only dimension check.
    pub(crate) fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(&ihdr);
        bytes.extend_from_slice(&crc32fast::hash(&ihdr).to_be_bytes());
        // An empty IDAT: the decoder reads the header up to the first one.
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(b"IDAT");
        bytes.extend_from_slice(&crc32fast::hash(b"IDAT").to_be_bytes());
        bytes
    }

    #[test]
    fn more_than_50_megapixels_is_its_own_refusal() {
        // 8000 x 7000 = 56 MP: over the decode cap, refused by the header.
        let huge = png_header(8000, 7000);
        assert_eq!(
            check_dimensions(&huge, ImageFormat::Png),
            Err(EditErrorKind::ImageTooManyPixels)
        );
        // At the cap (50 MP exactly) and below: fine.
        assert_eq!(
            check_dimensions(&png_header(10_000, 5_000), ImageFormat::Png),
            Ok(())
        );
        assert_eq!(
            check_dimensions(&png_header(5712, 4284), ImageFormat::Png),
            Ok(())
        );
        // A header the decoder cannot read is left to the upload.
        assert_eq!(
            check_dimensions(b"\xFF\xD8\xFF\xE0", ImageFormat::Jpeg),
            Ok(())
        );
        // And the shrink itself says the same, never "larger than 20 MB".
        let source = EditSource {
            bytes: huge,
            format: ImageFormat::Png,
        };
        assert_eq!(
            fit_sources(vec![source], None, 16, u64::MAX).map(|_| ()),
            Err(EditErrorKind::ImageTooManyPixels)
        );
    }

    #[test]
    fn an_undecodable_image_that_must_shrink_is_unsupported() {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.resize(1024, 0);
        let broken = EditSource {
            bytes,
            format: ImageFormat::Png,
        };
        assert_eq!(
            fit_sources(vec![broken], None, 100, u64::MAX).map(|_| ()),
            Err(EditErrorKind::UnsupportedImage)
        );
    }
}
