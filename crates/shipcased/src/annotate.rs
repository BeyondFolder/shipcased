//! Drawing a step's highlight on its screenshot: the page dimmed except the target, a box
//! around the target, and a ring where the click landed.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use shipcased_trace::{Highlight, Point, Rect};

/// The highlight's colour: a saturated orange that stands out on light and dark pages.
const ACCENT: Rgb<u8> = Rgb([255, 90, 31]);
const WHITE: Rgb<u8> = Rgb([255, 255, 255]);
/// How much of the page's brightness stays outside the target (out of 256).
const DIM_KEEP: u32 = 150;
/// Space between the element and the box drawn around it, in image pixels.
const PADDING: f64 = 6.0;

/// An image ready to write, with the file extension that matches its encoding.
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

/// A frame's image, decoded, or `None` when it can't be decoded or is blank: one flat
/// colour, as a page shows before it paints.
pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let image = image::load_from_memory(bytes).ok()?;
    let (mut low, mut high) = (u8::MAX, u8::MIN);
    for pixel in image.to_luma8().pixels().step_by(97) {
        low = low.min(pixel.0[0]);
        high = high.max(pixel.0[0]);
    }
    (high.saturating_sub(low) >= 12).then_some(image)
}

/// Draws the highlight on a frame: `bytes` as recorded (JPEG or PNG), `image` decoded from
/// them. `css_width` is the viewport's width when the frame was recorded, in the CSS
/// pixels the point and box are measured in. With nothing to draw, the bytes are kept.
pub fn annotate(
    bytes: Vec<u8>,
    image: DynamicImage,
    highlight: Highlight,
    point: Option<Point>,
    bbox: Option<Rect>,
    css_width: f64,
) -> Result<Encoded, String> {
    let format = image::guess_format(&bytes).map_err(|err| err.to_string())?;
    let extension = if format == ImageFormat::Png {
        "png"
    } else {
        "jpg"
    };
    if highlight == Highlight::None || (bbox.is_none() && point.is_none()) {
        return Ok(Encoded { bytes, extension });
    }
    let mut image = image.into_rgb8();
    let scale = if css_width > 0.0 {
        f64::from(image.width()) / css_width
    } else {
        1.0
    };

    let scaled_box = bbox.map(|rect| Rect {
        x: rect.x * scale - PADDING,
        y: rect.y * scale - PADDING,
        width: rect.width * scale + 2.0 * PADDING,
        height: rect.height * scale + 2.0 * PADDING,
    });
    let scaled_point = point.map(|p| Point {
        x: p.x * scale,
        y: p.y * scale,
    });

    match highlight {
        Highlight::None => {}
        Highlight::Box | Highlight::Click => {
            if let Some(rect) = scaled_box {
                dim_outside(&mut image, rect);
                rectangle(&mut image, grow(rect, 1.0), 1.0, WHITE);
                rectangle(&mut image, rect, 3.0, ACCENT);
            }
            // A ring at the click point, only when there is no box: on top of a button it
            // would hide the button's label.
            if highlight == Highlight::Click
                && scaled_box.is_none()
                && let Some(p) = scaled_point
            {
                ring(&mut image, p, 15.0, 20.0, WHITE);
                ring(&mut image, p, 16.0, 19.0, ACCENT);
                ring(&mut image, p, 0.0, 4.5, ACCENT);
            }
        }
    }

    let mut out = Cursor::new(Vec::new());
    if format == ImageFormat::Png {
        image
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|err| err.to_string())?;
    } else {
        JpegEncoder::new_with_quality(&mut out, 88)
            .encode_image(&image)
            .map_err(|err| err.to_string())?;
    }
    Ok(Encoded {
        bytes: out.into_inner(),
        extension,
    })
}

fn grow(rect: Rect, by: f64) -> Rect {
    Rect {
        x: rect.x - by,
        y: rect.y - by,
        width: rect.width + 2.0 * by,
        height: rect.height + 2.0 * by,
    }
}

/// The pixel range `[start, end)` that a span covers inside `0..limit`.
fn span(start: f64, end: f64, limit: u32) -> (u32, u32) {
    let clamp = |v: f64| v.round().clamp(0.0, f64::from(limit)) as u32;
    (clamp(start), clamp(end))
}

fn dim_outside(image: &mut RgbImage, rect: Rect) {
    let (x0, x1) = span(rect.x, rect.x + rect.width, image.width());
    let (y0, y1) = span(rect.y, rect.y + rect.height, image.height());
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
            continue;
        }
        for channel in &mut pixel.0 {
            *channel = ((u32::from(*channel) * DIM_KEEP) >> 8) as u8;
        }
    }
}

/// A rectangle outline `thickness` pixels wide, drawn inward from `rect`'s edge.
fn rectangle(image: &mut RgbImage, rect: Rect, thickness: f64, color: Rgb<u8>) {
    let (x0, x1) = span(rect.x, rect.x + rect.width, image.width());
    let (y0, y1) = span(rect.y, rect.y + rect.height, image.height());
    let t = thickness.round() as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let edge = x < x0 + t || x + t >= x1 || y < y0 + t || y + t >= y1;
            if edge {
                image.put_pixel(x, y, color);
            }
        }
    }
}

/// Fills the pixels whose distance from `center` is between `inner` and `outer`.
fn ring(image: &mut RgbImage, center: Point, inner: f64, outer: f64, color: Rgb<u8>) {
    let (x0, x1) = span(center.x - outer, center.x + outer + 1.0, image.width());
    let (y0, y1) = span(center.y - outer, center.y + outer + 1.0, image.height());
    for y in y0..y1 {
        for x in x0..x1 {
            let dx = f64::from(x) + 0.5 - center.x;
            let dy = f64::from(y) + 0.5 - center.y;
            let distance = (dx * dx + dy * dy).sqrt();
            if distance >= inner && distance <= outer {
                image.put_pixel(x, y, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(image: &RgbImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_flat_frame_is_blank() {
        assert!(decode(&png(&RgbImage::from_pixel(64, 64, WHITE))).is_none());
        let mut busy = RgbImage::from_pixel(64, 64, WHITE);
        for x in 0..64 {
            for y in 20..30 {
                busy.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        assert!(decode(&png(&busy)).is_some());
    }

    #[test]
    fn the_box_is_drawn_at_the_scaled_position() {
        let frame = png(&RgbImage::from_pixel(200, 100, WHITE));
        let image = image::load_from_memory(&frame).unwrap();
        let encoded = annotate(
            frame,
            image,
            Highlight::Click,
            Some(Point { x: 50.0, y: 25.0 }),
            Some(Rect {
                x: 40.0,
                y: 20.0,
                width: 20.0,
                height: 10.0,
            }),
            // The frame is half the viewport's size.
            400.0,
        )
        .unwrap();
        assert_eq!(encoded.extension, "png");
        let image = image::load_from_memory(&encoded.bytes).unwrap().to_rgb8();
        // The box's edge, at (40, 20) - 6 in image pixels, is drawn; its middle is not dimmed.
        assert_eq!(*image.get_pixel(15, 12), ACCENT);
        assert_eq!(*image.get_pixel(25, 12), WHITE);
        // Far from the target, the page is dimmed.
        assert_eq!(image.get_pixel(190, 90).0[0], ((255 * DIM_KEEP) >> 8) as u8);
    }
}
