//! What the screencast frames look like, for picking one that shows a step once the page has
//! settled (`docs/architecture.md`, "Which frame shows a step"). Each frame is read as a small
//! grey thumbnail and compared with its neighbours: no image recognition, only how much the
//! picture changes from one frame to the next.

use std::collections::HashMap;

use crate::{FrameReader, Run};

/// The thumbnail's size: enough to see a dialog fade in or a page scroll, small enough to
/// compare frames quickly.
const WIDTH: u32 = 160;
const HEIGHT: u32 = 90;

/// A frame is still when no frame in the next `HORIZON_MS` differs from it by more than
/// `STILL` (mean brightness difference, 0 to 255): a dialog or form fading in over 300 ms
/// changes by 0.3 to 10 per frame, a blinking caret, a spinner or a loading skeleton's shimmer
/// by less than 0.3. A frame is settled when it is still by half that: the slow end of a fade.
const HORIZON_MS: f64 = 200.0;
const STILL: f64 = 1.0;
/// Two frames this different show different pages (a navigation): the first one is how the
/// old page was left, settled or not.
pub(crate) const SWAP: f64 = 40.0;

/// The frames' thumbnails, read when first needed. Without a reader (a run made in a unit
/// test), every frame counts as settled and not blank, so frames are picked by position only.
pub(crate) struct Looks<'a> {
    run: &'a Run,
    reader: Option<FrameReader>,
    thumbs: HashMap<usize, Option<Thumb>>,
}

/// A frame's thumbnail.
struct Thumb {
    pixels: Vec<u8>,
}

impl<'a> Looks<'a> {
    /// Frames judged by position only.
    pub(crate) fn none(run: &'a Run) -> Self {
        Looks {
            run,
            reader: None,
            thumbs: HashMap::new(),
        }
    }

    /// Frames judged by their pictures, read from the run's trace.
    pub(crate) fn of(run: &'a Run) -> Self {
        Looks {
            reader: run.frame_reader().ok(),
            ..Looks::none(run)
        }
    }

    /// Frames that look like `thumbs`, one per frame, each [`WIDTH`] by [`HEIGHT`].
    #[cfg(test)]
    pub(crate) fn with_thumbs(run: &'a Run, thumbs: Vec<Vec<u8>>) -> Self {
        Looks {
            thumbs: thumbs
                .into_iter()
                .enumerate()
                .map(|(i, pixels)| (i, Some(Thumb { pixels })))
                .collect(),
            ..Looks::none(run)
        }
    }

    fn thumb_of(&mut self, i: usize) -> Option<&Thumb> {
        if !self.thumbs.contains_key(&i) {
            let thumb = self.reader.as_mut().and_then(|reader| {
                let bytes = reader.image(&self.run.frames[i])?;
                let image = image::load_from_memory(&bytes).ok()?;
                Some(Thumb {
                    pixels: image
                        .resize_exact(WIDTH, HEIGHT, image::imageops::FilterType::Triangle)
                        .to_luma8()
                        .into_raw(),
                })
            });
            self.thumbs.insert(i, thumb);
        }
        self.thumbs.get(&i).and_then(Option::as_ref)
    }

    fn thumb(&mut self, i: usize) -> Option<&[u8]> {
        self.thumb_of(i).map(|thumb| thumb.pixels.as_slice())
    }

    /// Whether frame `i` is one flat colour, as a page shows before it paints (the guide and
    /// the video skip such frames too). Unreadable is not blank: it can't be judged.
    pub(crate) fn blank(&mut self, i: usize) -> bool {
        self.thumb(i).is_some_and(|thumb| {
            let low = thumb.iter().min().copied().unwrap_or(0);
            let high = thumb.iter().max().copied().unwrap_or(0);
            high.saturating_sub(low) < 12
        })
    }

    /// How different frames `a` and `b` look: the mean brightness difference, 0 to 255.
    /// 0 when either can't be read.
    pub(crate) fn diff(&mut self, a: usize, b: usize) -> f64 {
        let Some(a) = self.thumb(a).map(<[u8]>::to_vec) else {
            return 0.0;
        };
        let Some(b) = self.thumb(b) else {
            return 0.0;
        };
        mean_diff(&a, b, 0)
    }

    /// Whether the page is still in frame `i`: nothing much changes in the frames of the next
    /// [`HORIZON_MS`] (up to a new page, which ends the old one as it was).
    pub(crate) fn still(&mut self, i: usize) -> bool {
        self.quiet(i, STILL)
    }

    /// Whether the page has settled in frame `i`: still, and even the end of a fade is over.
    pub(crate) fn settled(&mut self, i: usize) -> bool {
        self.quiet(i, STILL / 2.0)
    }

    /// Whether the page was in the middle of a change when frame `i` was recorded: both the
    /// frame before it and the one after it, within [`HORIZON_MS`], differ from it by more
    /// than [`STILL`] (a dialog fading in; text typed into a field, or a page that changed
    /// once and stopped, isn't).
    pub(crate) fn arriving(&mut self, i: usize) -> bool {
        let frames = &self.run.frames;
        let (context, at) = (frames[i].context, frames[i].timestamp);
        let near = |j: &usize| {
            frames[*j].context == context && (frames[*j].timestamp - at).abs() <= HORIZON_MS
        };
        let previous = (0..i)
            .rev()
            .find(|j| frames[*j].context == context)
            .filter(near);
        let next = (i + 1..frames.len())
            .find(|j| frames[*j].context == context)
            .filter(near);
        let (Some(previous), Some(next)) = (previous, next) else {
            return false;
        };
        let moving = |diff: f64| diff > STILL && diff < SWAP;
        moving(self.diff(previous, i)) && moving(self.diff(i, next))
    }

    fn quiet(&mut self, i: usize, still: f64) -> bool {
        let frames = &self.run.frames;
        let (context, until) = (frames[i].context, frames[i].timestamp + HORIZON_MS);
        let later: Vec<usize> = (i + 1..frames.len())
            .filter(|&j| frames[j].context == context)
            .take_while(|&j| frames[j].timestamp <= until)
            .collect();
        let mut previous = i;
        for j in later {
            if self.diff(previous, j) >= SWAP {
                break;
            }
            if self.diff(i, j) > still {
                return false;
            }
            previous = j;
        }
        true
    }

    /// Whether frames `a` and `b` look different at all: by more than a settled page moves.
    pub(crate) fn changed(&mut self, a: usize, b: usize) -> bool {
        self.diff(a, b) > STILL / 2.0
    }

    /// Whether the page scrolled from frame `a` to frame `b`: they differ, and moving one up
    /// or down makes them mostly alike. A box measured on one doesn't fit the other.
    pub(crate) fn scrolled(&mut self, a: usize, b: usize) -> bool {
        let Some(a) = self.thumb(a).map(<[u8]>::to_vec) else {
            return false;
        };
        let Some(b) = self.thumb(b) else {
            return false;
        };
        let still = mean_diff(&a, b, 0);
        if still <= 2.0 * STILL {
            return false;
        }
        let rows = HEIGHT as i32;
        (1..=rows / 3)
            .flat_map(|dy| [dy, -dy])
            .any(|dy| mean_diff(&a, b, dy) < still / 3.0)
    }
}

/// The mean brightness difference between thumbnails `a` and `b`, with `b`'s rows moved up
/// by `dy` (down when negative), over the rows both cover.
fn mean_diff(a: &[u8], b: &[u8], dy: i32) -> f64 {
    let (width, height) = (WIDTH as usize, HEIGHT as i32);
    let (mut sum, mut count) = (0u64, 0u64);
    for y in 0.max(-dy)..height.min(height - dy) {
        let (row_a, row_b) = (y as usize * width, (y + dy) as usize * width);
        for x in 0..width {
            sum += u64::from(a[row_a + x].abs_diff(b[row_b + x]));
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        sum as f64 / count as f64
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A page of text lines, `offset` rows down.
    pub(crate) fn page(offset: i32) -> Vec<u8> {
        let mut thumb = vec![250u8; (WIDTH * HEIGHT) as usize];
        for y in 0..HEIGHT as i32 {
            let line = (y - offset).rem_euclid(9) < 2;
            for x in 10..150 {
                if line && (x / 7) % 3 != 0 {
                    thumb[y as usize * WIDTH as usize + x] = 40;
                }
            }
        }
        thumb
    }

    /// `page` with a dark dialog over its middle, `shown` (0 to 1) of the way faded in.
    pub(crate) fn dialog(shown: f64) -> Vec<u8> {
        let mut thumb = page(0);
        for y in 25..65 {
            for x in 40..120 {
                let at = y * WIDTH as usize + x;
                let under = f64::from(thumb[at]);
                thumb[at] = (under + (30.0 - under) * shown).round() as u8;
            }
        }
        thumb
    }

    #[test]
    fn a_scroll_is_told_from_a_fade() {
        let run = Run {
            frames: (0..4)
                .map(|i| crate::Frame {
                    entry: String::new(),
                    timestamp: f64::from(i) * 20.0,
                    width: 1280.0,
                    context: 0,
                    pos: i as usize,
                })
                .collect(),
            ..Run::default()
        };
        let mut looks = Looks::with_thumbs(&run, vec![page(0), page(6), dialog(0.0), dialog(0.5)]);
        assert!(looks.scrolled(0, 1));
        assert!(!looks.scrolled(2, 3));
        assert!(looks.changed(2, 3));
        assert!(!looks.still(2));
        assert!(looks.settled(3));
    }

    #[test]
    fn a_moved_page_matches_when_moved_back() {
        let (a, b) = (page(0), page(4));
        assert!(mean_diff(&a, &b, 0) > 10.0);
        assert!(mean_diff(&a, &b, 4) < 0.01);
        assert!(mean_diff(&a, &a, 0) < 0.01);
    }
}
