//! Drawing the video's frames: the page through the camera, the cursor, the click's ring,
//! the target's box, the caption bar and the cards, with the embedded Inter font.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};
use shipcased_trace::{Point, Rect};

/// The video's size.
pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;

/// Where the page shows, in video pixels: 16:9-ish, above the caption bar
/// (`timeline::ASPECT` is its shape).
pub const SLOT: Rect = Rect {
    x: 140.0,
    y: 14.0,
    width: 1000.0,
    height: 562.0,
};
/// Where the caption bar starts.
const BAR_Y: u32 = 584;

const BACKGROUND: [u8; 3] = [16, 19, 27];
/// Around a page whose shape differs from the slot's.
const PAGE_EMPTY: [u8; 3] = [30, 34, 45];
const WHITE: [u8; 3] = [255, 255, 255];
const MUTED: [u8; 3] = [158, 166, 182];
const SOFT: [u8; 3] = [214, 219, 228];
/// The guide's highlight colour.
pub const ACCENT: [u8; 3] = [255, 90, 31];

static MEDIUM: &[u8] = include_bytes!("../fonts/Inter-Medium.ttf");
static BOLD: &[u8] = include_bytes!("../fonts/Inter-Bold.ttf");

/// The fonts and the pieces drawn on every frame, made once.
pub struct Kit {
    medium: FontRef<'static>,
    bold: FontRef<'static>,
    cursor: Sprite,
    /// The background of a step scene: the slot's frame, without the page or the caption.
    stage: RgbImage,
}

impl Kit {
    pub fn new() -> Self {
        let medium = FontRef::try_from_slice(MEDIUM).expect("the embedded Inter Medium");
        let bold = FontRef::try_from_slice(BOLD).expect("the embedded Inter Bold");
        let mut stage = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb(BACKGROUND));
        // A soft shadow and a thin edge around the page.
        for grow in (1..=10).rev() {
            let alpha = 0.05 * (1.0 - f64::from(grow) / 11.0);
            fill_rect(&mut stage, expand(SLOT, f64::from(grow)), [0, 0, 0], alpha);
        }
        fill_rect(&mut stage, expand(SLOT, 1.0), [70, 76, 92], 1.0);
        Self {
            medium,
            bold,
            cursor: Sprite::cursor(),
            stage,
        }
    }

    /// The step scene's background.
    pub fn stage(&self) -> &RgbImage {
        &self.stage
    }

    /// The caption bar of a step scene: the section's name and the step's number above,
    /// the sentence below. Drawn once per scene, copied onto each frame by [`Kit::bar`].
    pub fn caption(&self, section: Option<&str>, counter: &str, sentence: &str) -> RgbImage {
        let mut bar = RgbImage::from_pixel(WIDTH, HEIGHT - BAR_Y, Rgb(BACKGROUND));
        let left = SLOT.x as f32;
        let width = SLOT.width as f32;
        let (size, lines) = fit(&self.medium, &[34.0, 29.0], sentence, width, 2);
        let line_height = size * 1.28;
        let label = 20.0;
        let counter_width = text_width(&self.medium, label, counter);
        let label_baseline = 28.0;
        if let Some(section) = section {
            let room = width - counter_width - 24.0;
            let section = ellipsize(&self.bold, label, &section.to_uppercase(), room);
            let at = (left, label_baseline);
            draw_text(&mut bar, &self.bold, label, at, &section, ACCENT, 1.0);
        }
        let at = (left + width - counter_width, label_baseline);
        draw_text(&mut bar, &self.medium, label, at, counter, MUTED, 1.0);
        // The sentence sits in the space under the label, centred on one or two lines.
        let top = 36.0;
        let room = (HEIGHT - BAR_Y) as f32 - top - 8.0;
        let block = line_height * lines.len() as f32;
        let mut baseline = top + (room - block) / 2.0 + size * 0.98;
        for line in &lines {
            draw_text(
                &mut bar,
                &self.medium,
                size,
                (left, baseline),
                line,
                WHITE,
                1.0,
            );
            baseline += line_height;
        }
        bar
    }

    /// Copies a caption bar onto a frame.
    pub fn bar(&self, frame: &mut RgbImage, bar: &RgbImage) {
        imageops::replace(frame, bar, 0, i64::from(BAR_Y));
    }

    /// The opening card: the title and the intro over the app's first screen, blurred.
    pub fn title_card(&self, backdrop: Option<&RgbImage>, title: &str, intro: &str) -> RgbImage {
        let mut card = blurred(backdrop);
        let (title_size, title_lines) =
            centred_fit(&self.bold, &[60.0, 50.0, 42.0], title, 1040.0, 3);
        let (intro_size, intro_lines) = if intro.is_empty() {
            (0.0, Vec::new())
        } else {
            centred_fit(&self.medium, &[28.0, 25.0, 22.0], intro, 900.0, 6)
        };
        let gap = if intro_lines.is_empty() { 0.0 } else { 30.0 };
        let height = title_lines.len() as f32 * title_size * 1.15
            + gap
            + intro_lines.len() as f32 * intro_size * 1.45;
        let mut y = (HEIGHT as f32 - height) / 2.0;
        let bar_width = 64.0;
        fill_rect(
            &mut card,
            Rect {
                x: f64::from((WIDTH as f32 - bar_width) / 2.0),
                y: f64::from(y - 34.0),
                width: f64::from(bar_width),
                height: 5.0,
            },
            ACCENT,
            1.0,
        );
        for line in &title_lines {
            y += title_size * 1.15;
            centred(
                &mut card,
                &self.bold,
                title_size,
                y - title_size * 0.2,
                line,
                WHITE,
            );
        }
        y += gap;
        for line in &intro_lines {
            y += intro_size * 1.45;
            centred(
                &mut card,
                &self.medium,
                intro_size,
                y - intro_size * 0.3,
                line,
                SOFT,
            );
        }
        card
    }

    /// A test's card: "Part 2 of 3" and its heading.
    pub fn test_card(&self, backdrop: Option<&RgbImage>, label: &str, heading: &str) -> RgbImage {
        let mut card = blurred(backdrop);
        let (size, lines) = centred_fit(&self.bold, &[52.0, 44.0, 38.0], heading, 1040.0, 3);
        let height = 46.0 + lines.len() as f32 * size * 1.18;
        let mut y = (HEIGHT as f32 - height) / 2.0 + 22.0;
        centred(
            &mut card,
            &self.bold,
            24.0,
            y,
            &label.to_uppercase(),
            ACCENT,
        );
        y += 24.0;
        for line in &lines {
            y += size * 1.18;
            centred(&mut card, &self.bold, size, y - size * 0.18, line, WHITE);
        }
        card
    }

    /// The closing card: the title again, and what the video was made from.
    pub fn end_card(&self, backdrop: Option<&RgbImage>, title: &str, summary: &str) -> RgbImage {
        let mut card = blurred(backdrop);
        let centre = Point {
            x: f64::from(WIDTH) / 2.0,
            y: 250.0,
        };
        disc(&mut card, centre, 38.0, ACCENT, 1.0, full_frame());
        check(&mut card, centre, WHITE);
        let (size, lines) = centred_fit(&self.bold, &[44.0, 38.0, 32.0], title, 1040.0, 2);
        let mut y = 330.0;
        for line in &lines {
            y += size * 1.2;
            centred(&mut card, &self.bold, size, y, line, WHITE);
        }
        centred(&mut card, &self.medium, 24.0, y + 52.0, summary, SOFT);
        centred(
            &mut card,
            &self.medium,
            18.0,
            680.0,
            "Made with shipcased",
            MUTED,
        );
        card
    }

    /// Draws the cursor with its tip at `tip`, in video pixels.
    pub fn cursor(&self, frame: &mut RgbImage, tip: (f64, f64)) {
        self.cursor.draw(frame, tip, slot_clip());
    }

    /// A pressed key's badge, centred under `anchor` (video pixels), faded by `alpha`.
    pub fn key(&self, frame: &mut RgbImage, label: &str, anchor: (f64, f64), alpha: f64) {
        let size = 26.0;
        let width = f64::from(text_width(&self.bold, size, label)) + 36.0;
        let height = 46.0;
        let x = (anchor.0 - width / 2.0).clamp(SLOT.x + 8.0, SLOT.x + SLOT.width - width - 8.0);
        let y = (anchor.1 + 14.0).min(SLOT.y + SLOT.height - height - 8.0);
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        rounded_rect(
            frame,
            rect,
            9.0,
            None,
            [24, 27, 36],
            0.92 * alpha,
            slot_clip(),
        );
        rounded_rect(frame, rect, 9.0, Some(2.0), ACCENT, alpha, slot_clip());
        let at = ((x + 18.0) as f32, (y + 32.0) as f32);
        draw_text(frame, &self.bold, size, at, label, WHITE, alpha);
    }
}

/// The whole frame, as a clip rectangle.
fn full_frame() -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: f64::from(WIDTH),
        height: f64::from(HEIGHT),
    }
}

/// The page area, as a clip rectangle.
pub fn slot_clip() -> Rect {
    SLOT
}

fn expand(rect: Rect, by: f64) -> Rect {
    Rect {
        x: rect.x - by,
        y: rect.y - by,
        width: rect.width + 2.0 * by,
        height: rect.height + 2.0 * by,
    }
}

/// The page as the camera sees it: `before` blended into `after` by `mix` (0 to 1), with
/// what is being typed. `camera` is in the pictures' pixels.
pub struct Page<'a> {
    pub before: &'a RgbImage,
    pub after: &'a RgbImage,
    pub mix: f64,
    pub typing: Option<Typing>,
    pub camera: Rect,
}

/// Text appearing in a field as it is typed: inside `field` (the box's inside, in picture
/// pixels), the after picture left of the caret and the field's own colour right of it,
/// so a placeholder doesn't show through. The caret moves from the field's left edge to
/// `ink`, where the typed text ends, as `progress` goes from 0 to 1.
#[derive(Debug, Clone, Copy)]
pub struct Typing {
    pub field: Rect,
    pub ink: f64,
    pub fill: [u8; 3],
    pub progress: f64,
}

/// Where a point of the picture shows in the video, for a camera.
pub fn to_video(camera: Rect, p: Point) -> (f64, f64) {
    let scale = SLOT.width / camera.width;
    (
        SLOT.x + (p.x - camera.x) * scale,
        SLOT.y + (p.y - camera.y) * scale,
    )
}

/// A rectangle of the picture as it shows in the video.
pub fn rect_to_video(camera: Rect, rect: Rect) -> Rect {
    let (x, y) = to_video(
        camera,
        Point {
            x: rect.x,
            y: rect.y,
        },
    );
    let scale = SLOT.width / camera.width;
    Rect {
        x,
        y,
        width: rect.width * scale,
        height: rect.height * scale,
    }
}

/// One axis of the camera's mapping, for a pixel of the slot: the two source pixels and
/// the weight of the second, or `None` outside the picture.
fn taps(start: f64, scale: f64, index: u32, limit: u32) -> Option<(u32, u32, f32)> {
    let source = start + (f64::from(index) + 0.5) * scale - 0.5;
    if source < -0.5 || source > f64::from(limit) - 0.5 {
        return None;
    }
    let source = source.clamp(0.0, f64::from(limit - 1));
    let low = source.floor();
    let high = (low + 1.0).min(f64::from(limit - 1));
    Some((low as u32, high as u32, (source - low) as f32))
}

/// Draws the page into the slot, bilinear, a band of rows per thread.
pub fn page(frame: &mut RgbImage, page: &Page) {
    let (width, height) = page.before.dimensions();
    let scale = page.camera.width / SLOT.width;
    let columns: Vec<_> = (0..SLOT.width as u32)
        .map(|i| taps(page.camera.x, scale, i, width))
        .collect();
    let same_size = page.after.dimensions() == (width, height);
    let mix = if same_size {
        page.mix.clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let typing = page.typing.filter(|_| same_size);
    let row_bytes = width as usize * 3;
    let sample = |raw: &[u8], (x0, x1, fx): (u32, u32, f32), (y0, y1, fy): (u32, u32, f32)| {
        let at = |x: u32, y: u32| y as usize * row_bytes + x as usize * 3;
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        let mut out = [0.0f32; 3];
        for (k, value) in out.iter_mut().enumerate() {
            let top = f32::from(raw[a + k]) * (1.0 - fx) + f32::from(raw[b + k]) * fx;
            let bottom = f32::from(raw[c + k]) * (1.0 - fx) + f32::from(raw[d + k]) * fx;
            *value = top * (1.0 - fy) + bottom * fy;
        }
        out
    };
    let pixel = |column: (u32, u32, f32), row: (u32, u32, f32)| -> [u8; 3] {
        let (before, after) = (page.before.as_raw(), page.after.as_raw());
        if mix >= 1.0 {
            return round(sample(after, column, row));
        }
        let mut value = match typing {
            Some(typing) => {
                let x = f64::from(column.0) + f64::from(column.2);
                let y = f64::from(row.0) + f64::from(row.2);
                let field = typing.field;
                if x >= field.x
                    && x < field.x + field.width
                    && y >= field.y
                    && y < field.y + field.height
                {
                    let caret = field.x + (typing.ink - field.x) * typing.progress;
                    if x < caret {
                        sample(after, column, row)
                    } else {
                        typing.fill.map(f32::from)
                    }
                } else {
                    sample(before, column, row)
                }
            }
            None => sample(before, column, row),
        };
        if mix > 0.0 {
            let other = sample(after, column, row);
            for k in 0..3 {
                value[k] = value[k] * (1.0 - mix) + other[k] * mix;
            }
        }
        round(value)
    };

    let stride = WIDTH as usize * 3;
    let top = SLOT.y as usize;
    let rows = SLOT.height as usize;
    let left = SLOT.x as usize * 3;
    let band = &mut frame.as_mut()[top * stride..(top + rows) * stride];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let per_thread = rows.div_ceil(threads);
    std::thread::scope(|scope| {
        for (n, chunk) in band.chunks_mut(per_thread * stride).enumerate() {
            let (columns, pixel) = (&columns, &pixel);
            scope.spawn(move || {
                for (r, line) in chunk.chunks_mut(stride).enumerate() {
                    let j = (n * per_thread + r) as u32;
                    let row = taps(page.camera.y, scale, j, height);
                    let line = &mut line[left..left + columns.len() * 3];
                    for (out, column) in line.as_chunks_mut::<3>().0.iter_mut().zip(columns) {
                        let value = match (column, row) {
                            (Some(column), Some(row)) => pixel(*column, row),
                            _ => PAGE_EMPTY,
                        };
                        *out = value;
                    }
                }
            });
        }
    });
}

fn round(value: [f32; 3]) -> [u8; 3] {
    value.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8)
}

/// `a` blended towards `b` by `t` (0 to 1), into `a`.
pub fn crossfade(a: &mut RgbImage, b: &RgbImage, t: f64) {
    let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
    for (x, y) in a.iter_mut().zip(b.iter()) {
        *x = ((u32::from(*x) * (256 - t) + u32::from(*y) * t) >> 8) as u8;
    }
}

/// The pixel range a rectangle covers, inside `clip`.
fn pixels(rect: Rect, clip: Rect) -> Option<(u32, u32, u32, u32)> {
    let x0 = rect.x.max(clip.x).max(0.0).floor();
    let y0 = rect.y.max(clip.y).max(0.0).floor();
    let x1 = (rect.x + rect.width)
        .min(clip.x + clip.width)
        .min(f64::from(WIDTH))
        .ceil();
    let y1 = (rect.y + rect.height)
        .min(clip.y + clip.height)
        .min(f64::from(HEIGHT))
        .ceil();
    (x1 > x0 && y1 > y0).then_some((x0 as u32, y0 as u32, x1 as u32, y1 as u32))
}

fn blend(frame: &mut RgbImage, x: u32, y: u32, color: [u8; 3], alpha: f64) {
    if alpha <= 0.0 || x >= frame.width() || y >= frame.height() {
        return;
    }
    let alpha = alpha.min(1.0);
    let pixel = frame.get_pixel_mut(x, y);
    for (channel, color) in pixel.0.iter_mut().zip(color) {
        let mixed = f64::from(*channel) * (1.0 - alpha) + f64::from(color) * alpha;
        *channel = mixed.round() as u8;
    }
}

fn fill_rect(frame: &mut RgbImage, rect: Rect, color: [u8; 3], alpha: f64) {
    if let Some((x0, y0, x1, y1)) = pixels(rect, full_frame()) {
        for y in y0..y1 {
            for x in x0..x1 {
                blend(frame, x, y, color, alpha);
            }
        }
    }
}

/// A rounded rectangle, filled or (`stroke`) outlined, antialiased, inside `clip`.
pub fn rounded_rect(
    frame: &mut RgbImage,
    rect: Rect,
    radius: f64,
    stroke: Option<f64>,
    color: [u8; 3],
    alpha: f64,
    clip: Rect,
) {
    let margin = stroke.unwrap_or(0.0) + 1.0;
    let Some((x0, y0, x1, y1)) = pixels(expand(rect, margin), clip) else {
        return;
    };
    let half_w = rect.width / 2.0;
    let half_h = rect.height / 2.0;
    let radius = radius.min(half_w).min(half_h);
    let cx = rect.x + half_w;
    let cy = rect.y + half_h;
    for y in y0..y1 {
        for x in x0..x1 {
            // Signed distance to the rounded rectangle's edge.
            let qx = (f64::from(x) + 0.5 - cx).abs() - (half_w - radius);
            let qy = (f64::from(y) + 0.5 - cy).abs() - (half_h - radius);
            let outside = qx.max(0.0).hypot(qy.max(0.0));
            let distance = outside + qx.max(qy).min(0.0) - radius;
            let coverage = match stroke {
                Some(width) => (width / 2.0 + 0.5 - (distance + width / 2.0).abs()).clamp(0.0, 1.0),
                None => (0.5 - distance).clamp(0.0, 1.0),
            };
            blend(frame, x, y, color, alpha * coverage);
        }
    }
}

/// A ring around `centre`, antialiased, inside `clip`.
pub fn ring(
    frame: &mut RgbImage,
    centre: (f64, f64),
    radius: f64,
    width: f64,
    color: [u8; 3],
    alpha: f64,
    clip: Rect,
) {
    let extent = radius + width;
    let area = Rect {
        x: centre.0 - extent,
        y: centre.1 - extent,
        width: 2.0 * extent,
        height: 2.0 * extent,
    };
    let Some((x0, y0, x1, y1)) = pixels(area, clip) else {
        return;
    };
    for y in y0..y1 {
        for x in x0..x1 {
            let distance = (f64::from(x) + 0.5 - centre.0).hypot(f64::from(y) + 0.5 - centre.1);
            let coverage = (width / 2.0 + 0.5 - (distance - radius).abs()).clamp(0.0, 1.0);
            blend(frame, x, y, color, alpha * coverage);
        }
    }
}

/// A filled circle, antialiased.
pub fn disc(
    frame: &mut RgbImage,
    centre: Point,
    radius: f64,
    color: [u8; 3],
    alpha: f64,
    clip: Rect,
) {
    ring(
        frame,
        (centre.x, centre.y),
        radius / 2.0,
        radius,
        color,
        alpha,
        clip,
    );
}

/// A tick mark in a circle of radius about 38 at `centre`.
fn check(frame: &mut RgbImage, centre: Point, color: [u8; 3]) {
    let points = [(-16.0, 1.0), (-5.0, 12.0), (17.0, -11.0)];
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let steps = 60;
        for i in 0..=steps {
            let t = f64::from(i) / f64::from(steps);
            let p = (
                centre.x + a.0 + (b.0 - a.0) * t,
                centre.y + a.1 + (b.1 - a.1) * t,
            );
            ring(frame, p, 0.0, 7.0, color, 1.0, full_frame());
        }
    }
}

/// The app's screen, blurred and darkened, as a card's background; plain without one.
fn blurred(backdrop: Option<&RgbImage>) -> RgbImage {
    let Some(backdrop) = backdrop else {
        return RgbImage::from_pixel(WIDTH, HEIGHT, Rgb(BACKGROUND));
    };
    let small = imageops::resize(backdrop, 64, 36, FilterType::Triangle);
    let mut card = imageops::resize(&small, WIDTH, HEIGHT, FilterType::Triangle);
    for pixel in card.pixels_mut() {
        for (channel, background) in pixel.0.iter_mut().zip(BACKGROUND) {
            let value = f64::from(*channel) * 0.22 + f64::from(background) * 0.7;
            *channel = value.min(255.0) as u8;
        }
    }
    card
}

/// An image with transparency, drawn over frames.
struct Sprite {
    width: u32,
    height: u32,
    /// Premultiplied-free RGBA.
    pixels: Vec<[f64; 4]>,
    /// The pixel of the sprite that goes at the drawing position.
    anchor: (f64, f64),
}

impl Sprite {
    /// The arrow pointer: white with a dark outline and a soft shadow, about 36 pixels
    /// tall so it reads on a phone.
    fn cursor() -> Self {
        const SCALE: f64 = 1.5;
        const MARGIN: f64 = 4.0;
        let shape: Vec<(f64, f64)> = [
            (0.0, 0.0),
            (0.0, 21.0),
            (5.0, 16.0),
            (8.5, 23.5),
            (11.5, 22.0),
            (8.0, 15.0),
            (15.0, 15.0),
        ]
        .iter()
        .map(|(x, y)| (x * SCALE + MARGIN, y * SCALE + MARGIN))
        .collect();
        let width = (15.0 * SCALE + 2.0 * MARGIN + 3.0).ceil() as u32;
        let height = (23.5 * SCALE + 2.0 * MARGIN + 3.0).ceil() as u32;
        let outline = 1.4;
        let mut pixels = Vec::with_capacity((width * height) as usize);
        const SUB: u32 = 4;
        for y in 0..height {
            for x in 0..width {
                let mut color = [0.0; 3];
                let mut covered = 0.0;
                let mut shadow = 0.0;
                for sy in 0..SUB {
                    for sx in 0..SUB {
                        let p = (
                            f64::from(x) + (f64::from(sx) + 0.5) / f64::from(SUB),
                            f64::from(y) + (f64::from(sy) + 0.5) / f64::from(SUB),
                        );
                        let inside = in_polygon(&shape, p);
                        let edge = edge_distance(&shape, p);
                        if edge < outline || inside {
                            let value = if inside && edge >= outline {
                                255.0
                            } else {
                                20.0
                            };
                            for c in &mut color {
                                *c += value;
                            }
                            covered += 1.0;
                        } else if in_polygon(&shape, (p.0 - 1.5, p.1 - 2.5)) {
                            shadow += 1.0;
                        }
                    }
                }
                let n = f64::from(SUB * SUB);
                let alpha = covered / n;
                let shadow = shadow / n * 0.35;
                let total = alpha + shadow * (1.0 - alpha);
                let rgb = if covered > 0.0 {
                    let c = color.map(|c| c / covered);
                    // Over the shadow's black.
                    c.map(|c| c * alpha / total.max(1e-9))
                } else {
                    [0.0; 3]
                };
                pixels.push([rgb[0], rgb[1], rgb[2], total]);
            }
        }
        Self {
            width,
            height,
            pixels,
            anchor: (MARGIN, MARGIN),
        }
    }

    fn draw(&self, frame: &mut RgbImage, at: (f64, f64), clip: Rect) {
        let left = (at.0 - self.anchor.0).round() as i64;
        let top = (at.1 - self.anchor.1).round() as i64;
        for y in 0..self.height {
            for x in 0..self.width {
                let (fx, fy) = (left + i64::from(x), top + i64::from(y));
                if (fx as f64) < clip.x
                    || (fy as f64) < clip.y
                    || fx as f64 >= clip.x + clip.width
                    || fy as f64 >= clip.y + clip.height
                    || fx < 0
                    || fy < 0
                {
                    continue;
                }
                let [r, g, b, a] = self.pixels[(y * self.width + x) as usize];
                blend(frame, fx as u32, fy as u32, [r as u8, g as u8, b as u8], a);
            }
        }
    }
}

fn in_polygon(points: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut inside = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let (a, b) = (points[i], points[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn edge_distance(points: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        best = best.min((p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy));
    }
    best
}

/// The width of `text` at `size` pixels.
fn text_width(font: &FontRef, size: f32, text: &str) -> f32 {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut previous = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(previous) = previous {
            width += scaled.kern(previous, id);
        }
        width += scaled.h_advance(id);
        previous = Some(id);
    }
    width
}

/// Draws `text` starting at `x` with its baseline at `baseline`, faded by `alpha`.
fn draw_text(
    frame: &mut RgbImage,
    font: &FontRef,
    size: f32,
    (x, baseline): (f32, f32),
    text: &str,
    color: [u8; 3],
    alpha: f64,
) {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let mut caret = x;
    let mut previous = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(previous) = previous {
            caret += scaled.kern(previous, id);
        }
        let glyph = id.with_scale_and_position(scale, point(caret, baseline));
        caret += scaled.h_advance(id);
        previous = Some(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let px = bounds.min.x as i64 + i64::from(gx);
            let py = bounds.min.y as i64 + i64::from(gy);
            if px >= 0 && py >= 0 {
                blend(
                    frame,
                    px as u32,
                    py as u32,
                    color,
                    alpha * f64::from(coverage),
                );
            }
        });
    }
}

fn centred(
    frame: &mut RgbImage,
    font: &FontRef,
    size: f32,
    baseline: f32,
    text: &str,
    color: [u8; 3],
) {
    let x = (WIDTH as f32 - text_width(font, size, text)) / 2.0;
    draw_text(frame, font, size, (x, baseline), text, color, 1.0);
}

/// Splits `text` into lines no wider than `width`, at spaces. A word wider than a line
/// gets a line of its own.
fn wrap(font: &FontRef, size: f32, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if text_width(font, size, &candidate) <= width || line.is_empty() {
            line = candidate;
        } else {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The largest of `sizes` at which `text` wraps into at most `max_lines` lines of `width`;
/// at the smallest, the lines past `max_lines` are cut with an ellipsis.
fn fit(
    font: &FontRef,
    sizes: &[f32],
    text: &str,
    width: f32,
    max_lines: usize,
) -> (f32, Vec<String>) {
    for &size in sizes {
        let lines = wrap(font, size, text, width);
        if lines.len() <= max_lines && lines.iter().all(|l| text_width(font, size, l) <= width) {
            return (size, lines);
        }
    }
    let size = sizes[sizes.len() - 1];
    let mut lines = wrap(font, size, text, width);
    if lines.len() > max_lines {
        let rest = lines[max_lines - 1..].join(" ");
        lines.truncate(max_lines - 1);
        lines.push(rest);
    }
    let lines = lines
        .into_iter()
        .map(|line| ellipsize(font, size, &line, width))
        .collect();
    (size, lines)
}

/// [`fit`], with the lines of centred text balanced: the narrowest width that still takes
/// as many lines, so a last line isn't left with one word.
fn centred_fit(
    font: &FontRef,
    sizes: &[f32],
    text: &str,
    width: f32,
    max_lines: usize,
) -> (f32, Vec<String>) {
    let (size, lines) = fit(font, sizes, text, width, max_lines);
    if lines.len() < 2 || lines.iter().any(|line| line.ends_with('…')) {
        return (size, lines);
    }
    let (mut low, mut high) = (width / 2.0, width);
    while high - low > 4.0 {
        let middle = (low + high) / 2.0;
        if wrap(font, size, text, middle).len() <= lines.len() {
            high = middle;
        } else {
            low = middle;
        }
    }
    (size, wrap(font, size, text, high))
}

/// `text`, cut with "…" to fit `width`.
fn ellipsize(font: &FontRef, size: f32, text: &str, width: f32) -> String {
    if text_width(font, size, text) <= width {
        return text.to_owned();
    }
    let mut cut: String = text.to_owned();
    while !cut.is_empty() && text_width(font, size, &format!("{cut}…")) > width {
        cut.pop();
    }
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_captions_wrap_then_shrink_then_cut() {
        let kit = Kit::new();
        let short = "Click the + New invoice button.";
        assert_eq!(
            fit(&kit.medium, &[34.0, 29.0], short, 1000.0, 2),
            (34.0, vec![short.to_owned()])
        );
        let long = "Type “Juniper Design Co.” in the Customer field, the name your customer \
                    uses on their own invoices, so that they recognise it and pay on time.";
        let (size, lines) = fit(&kit.medium, &[34.0, 29.0], long, 1000.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(
            lines
                .iter()
                .all(|l| text_width(&kit.medium, size, l) <= 1000.0)
        );
        let huge = long.repeat(4);
        let (_, lines) = fit(&kit.medium, &[34.0, 29.0], &huge, 1000.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
    }

    #[test]
    fn the_camera_maps_its_rectangle_onto_the_slot() {
        let camera = Rect {
            x: 100.0,
            y: 50.0,
            width: 500.0,
            height: 281.0,
        };
        assert_eq!(
            to_video(camera, Point { x: 100.0, y: 50.0 }),
            (SLOT.x, SLOT.y)
        );
        let (x, _) = to_video(camera, Point { x: 600.0, y: 50.0 });
        assert!((x - (SLOT.x + SLOT.width)).abs() < 1e-9);
    }
}
