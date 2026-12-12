//! When everything happens: the scenes in order with their lengths, and in each step
//! scene where the camera looks, where the cursor is, when the click lands and when the
//! page changes (`docs/architecture.md`, "The video"). Pure arithmetic on picture
//! coordinates; drawing is `draw.rs`'s job.

use shipcased_trace::{ActionKind, Point, Rect};

/// Frames per second of the video.
pub const FPS: u32 = 30;

/// The page area's aspect ratio in the video (`draw::SLOT`): the camera's rectangles
/// have it.
pub const ASPECT: f64 = 1000.0 / 562.0;
/// The most the camera zooms in, relative to the whole page.
pub const MAX_ZOOM: f64 = 1.8;
/// The share of the view a small target may fill, at most, along either axis.
const FILL: f64 = 0.4;

/// Narration starts this long after its scene does.
pub const SPEECH_DELAY: f64 = 0.25;
/// Scenes blend into each other over this long, at their start.
pub const CROSSFADE: f64 = 0.3;
/// Time after the narration ends before the next scene.
const TAIL: f64 = 0.45;
/// The cursor's and camera's move to the target.
const MOVE: f64 = 0.8;
/// Before and after pictures blend over this long.
const SWAP: f64 = 0.25;
/// The camera's move to show what changed, after the action.
const REVEAL_MOVE: f64 = 0.7;
/// The least time the result stays on screen after the action's animations end.
const HOLD: f64 = 0.8;
/// The click's ring.
pub const RIPPLE: f64 = 0.5;
/// How long a pressed key's badge stays.
pub const KEY_BADGE: f64 = 1.2;

/// A picture's size in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

/// What a scene shows, for timing.
#[derive(Debug, Clone)]
pub enum Shot {
    /// A title, test or end card.
    Card { min: f64 },
    /// One recorded step.
    Step(Beat),
}

/// A recorded step as the timeline needs it, in its picture's pixels.
#[derive(Debug, Clone)]
pub struct Beat {
    pub kind: ActionKind,
    pub size: Size,
    /// The element acted on.
    pub target: Option<Rect>,
    /// Where the click landed.
    pub point: Option<Point>,
    /// The part of the page that differs between the before and after pictures.
    pub changed: Option<Rect>,
    /// Characters typed, for the typing animation.
    pub typed: usize,
}

/// One scene of the video.
#[derive(Debug, Clone)]
pub struct Scene {
    /// Seconds from the start of the video, on a frame boundary.
    pub start: f64,
    /// Seconds, a whole number of frames.
    pub duration: f64,
    /// When its narration starts, in seconds from the start of the video.
    pub speech_at: Option<f64>,
    /// After this many seconds into the scene, its picture doesn't change any more.
    pub settle: f64,
    /// The camera, cursor and effects of a step scene.
    pub motion: Option<Motion>,
}

/// A step scene's animation, in seconds from the scene's start and picture pixels.
#[derive(Debug, Clone)]
pub struct Motion {
    /// The page area in view, with [`ASPECT`].
    pub camera: Track<Rect>,
    /// The cursor's tip; `None` while it is not shown (before the first step that points).
    pub cursor: Option<Track<Point>>,
    /// The click: when it lands, and where.
    pub press: Option<(f64, Point)>,
    /// The before picture blends into the after picture over this span.
    pub swap: Option<(f64, f64)>,
    /// What is typed appears in the field, left to right, over this span.
    pub typing: Option<(f64, f64)>,
    /// The target's box is drawn from the first time to the second.
    pub highlight: Option<(Rect, f64, f64)>,
    /// When the pressed key's badge appears.
    pub key_at: Option<f64>,
}

/// A value over time: keyframes, eased in and out between them.
#[derive(Debug, Clone)]
pub struct Track<T> {
    keys: Vec<(f64, T)>,
}

/// Linear interpolation, for [`Track`].
pub trait Lerp: Copy {
    fn lerp(self, other: Self, t: f64) -> Self;
}

impl Lerp for Point {
    fn lerp(self, other: Self, t: f64) -> Self {
        Point {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
        }
    }
}

impl Lerp for Rect {
    fn lerp(self, other: Self, t: f64) -> Self {
        Rect {
            x: self.x + (other.x - self.x) * t,
            y: self.y + (other.y - self.y) * t,
            width: self.width + (other.width - self.width) * t,
            height: self.height + (other.height - self.height) * t,
        }
    }
}

impl<T: Lerp> Track<T> {
    /// Keyframes by time; times must not decrease.
    pub fn new(keys: Vec<(f64, T)>) -> Self {
        assert!(!keys.is_empty(), "a track needs a keyframe");
        Self { keys }
    }

    /// The value at `t`: held before the first and after the last keyframe.
    pub fn at(&self, t: f64) -> T {
        let next = self.keys.partition_point(|(time, _)| *time <= t);
        if next == 0 {
            return self.keys[0].1;
        }
        let (t0, a) = self.keys[next - 1];
        match self.keys.get(next) {
            Some(&(t1, b)) if t1 > t0 => a.lerp(b, ease((t - t0) / (t1 - t0))),
            _ => a,
        }
    }

    /// When the last keyframe is reached.
    #[cfg(test)]
    pub fn end(&self) -> f64 {
        self.keys.last().map_or(0.0, |(t, _)| *t)
    }
}

/// Smoothstep-like ease in and out (cubic), for `t` in 0..=1.
pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// The whole picture in view: the rectangle with [`ASPECT`] that fits it, centred (it is
/// larger than the picture along one axis when the picture's shape differs).
pub fn full_view(size: Size) -> Rect {
    let (width, height) = if size.width / size.height >= ASPECT {
        (size.width, size.width / ASPECT)
    } else {
        (size.height * ASPECT, size.height)
    };
    Rect {
        x: (size.width - width) / 2.0,
        y: (size.height - height) / 2.0,
        width,
        height,
    }
}

/// The view zoomed in on `target`: centred on it, at most [`MAX_ZOOM`] in, with the target
/// filling at most [`FILL`] of it, then moved to stay inside the picture. It always holds
/// the part of the target that is inside the picture.
pub fn focus(target: Rect, size: Size) -> Rect {
    let full = full_view(size);
    let Some(target) = intersect(target, size) else {
        return full;
    };
    let zoom = (full.width * FILL / target.width.max(1.0))
        .min(full.height * FILL / target.height.max(1.0))
        .clamp(1.0, MAX_ZOOM);
    let width = full.width / zoom;
    let height = full.height / zoom;
    let rect = Rect {
        x: target.x + target.width / 2.0 - width / 2.0,
        y: target.y + target.height / 2.0 - height / 2.0,
        width,
        height,
    };
    inside(rect, size)
}

/// Moves `rect` into the picture along each axis it fits in; centres it along an axis it
/// doesn't.
fn inside(rect: Rect, size: Size) -> Rect {
    let place = |start: f64, length: f64, limit: f64| {
        if length <= limit {
            start.clamp(0.0, limit - length)
        } else {
            (limit - length) / 2.0
        }
    };
    Rect {
        x: place(rect.x, rect.width, size.width),
        y: place(rect.y, rect.height, size.height),
        ..rect
    }
}

/// The part of `rect` inside the picture, or `None` when none of it is.
fn intersect(rect: Rect, size: Size) -> Option<Rect> {
    let x0 = rect.x.max(0.0);
    let y0 = rect.y.max(0.0);
    let x1 = (rect.x + rect.width).min(size.width);
    let y1 = (rect.y + rect.height).min(size.height);
    (x1 > x0 && y1 > y0).then_some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// The smallest rectangle holding both.
pub fn union(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.width).max(b.x + b.width);
    let y1 = (a.y + a.height).max(b.y + b.height);
    Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// Whether `outer` holds all of `inner`.
pub fn contains(outer: Rect, inner: Rect) -> bool {
    const SLACK: f64 = 1e-6;
    inner.x >= outer.x - SLACK
        && inner.y >= outer.y - SLACK
        && inner.x + inner.width <= outer.x + outer.width + SLACK
        && inner.y + inner.height <= outer.y + outer.height + SLACK
}

/// A step's target as a rectangle: its box, else a small square around the click.
fn aim(beat: &Beat) -> Option<Rect> {
    beat.target.or(beat.point.map(|p| Rect {
        x: p.x - 20.0,
        y: p.y - 20.0,
        width: 40.0,
        height: 40.0,
    }))
}

fn centre(rect: Rect) -> Point {
    Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    }
}

/// Seconds rounded up to a whole number of frames.
fn frames(seconds: f64) -> f64 {
    (seconds * f64::from(FPS) - 1e-9).ceil().max(1.0) / f64::from(FPS)
}

/// Lays the scenes out in time. `speech[i]` is the length of scene `i`'s narration in
/// seconds (0 for none): a scene lasts at least as long as its narration plus a pause.
/// Each test starts with a card, which resets the camera and the cursor.
pub fn build(shots: &[Shot], speech: &[f64]) -> Vec<Scene> {
    let mut scenes = Vec::with_capacity(shots.len());
    let mut start = 0.0;
    let mut camera: Option<Rect> = None;
    let mut cursor: Option<Point> = None;
    for (shot, &speech) in shots.iter().zip(speech) {
        let spoken = speech > 0.0;
        let needs = if spoken {
            SPEECH_DELAY + speech + TAIL
        } else {
            0.0
        };
        let (duration, settle, motion) = match shot {
            Shot::Card { min } => {
                camera = None;
                cursor = None;
                (min.max(needs), CROSSFADE, None)
            }
            Shot::Step(beat) => {
                let (motion, settle) = step_motion(beat, &mut camera, &mut cursor);
                ((settle + HOLD).max(needs), settle, Some(motion))
            }
        };
        let duration = frames(duration);
        scenes.push(Scene {
            start,
            duration,
            speech_at: spoken.then_some(start + SPEECH_DELAY),
            settle: settle.max(CROSSFADE),
            motion,
        });
        // Sums of whole frames stay on frame boundaries; rounding keeps them exact.
        start = ((start + duration) * f64::from(FPS)).round() / f64::from(FPS);
    }
    scenes
}

/// A step scene's animation, and when it settles. Updates where the camera and cursor
/// are when the scene ends.
fn step_motion(
    beat: &Beat,
    camera: &mut Option<Rect>,
    cursor: &mut Option<Point>,
) -> (Motion, f64) {
    let full = full_view(beat.size);
    let from = camera.unwrap_or(full);
    let target = aim(beat);
    let navigation = matches!(beat.kind, ActionKind::Navigate | ActionKind::GoBack);
    let target = target.filter(|_| !navigation);
    let to = target.map_or(full, |target| focus(target, beat.size));

    // The cursor goes to the click, else the target's middle. It appears from the bottom
    // of the page the first time.
    let tip = beat.point.filter(|_| !navigation).or(target.map(centre));
    let cursor_track = tip.map(|tip| {
        let start = cursor.unwrap_or(Point {
            x: tip.x.max(beat.size.width * 0.5),
            y: beat.size.height * 0.92,
        });
        Track::new(vec![(0.0, start), (MOVE, tip)])
    });
    let cursor_track = cursor_track.or(cursor.map(|at| Track::new(vec![(0.0, at)])));

    let act = if navigation { 0.0 } else { MOVE };
    let mut press = None;
    let mut typing = None;
    let mut key_at = None;
    let swap_start = match beat.kind {
        ActionKind::Navigate | ActionKind::GoBack => 0.0,
        ActionKind::Fill | ActionKind::Type => {
            let length = (beat.typed as f64 * 0.06).clamp(0.4, 1.2);
            typing = Some((act + 0.1, act + 0.1 + length));
            act + 0.1 + length
        }
        ActionKind::Press => {
            key_at = Some(act);
            act + 0.15
        }
        ActionKind::Hover => act,
        _ => {
            press = tip.map(|tip| (act, tip));
            act + 0.25
        }
    };
    let swap = (swap_start, swap_start + SWAP);

    // After the action, the camera moves out to show what changed when it's out of view.
    let mut keys = vec![(0.0, from), (MOVE, to)];
    let mut end = swap.1;
    if let Some(changed) = beat.changed
        && !contains(to, changed)
    {
        let result = target.map_or(full, |target| focus(union(target, changed), beat.size));
        keys.push((swap.1 + 0.1, to));
        keys.push((swap.1 + 0.1 + REVEAL_MOVE, result));
        end = swap.1 + 0.1 + REVEAL_MOVE;
    }
    let camera_track = Track::new(keys);
    *camera = Some(camera_track.at(f64::INFINITY));
    if let Some(track) = &cursor_track {
        *cursor = Some(track.at(f64::INFINITY));
    }

    let clicked = press.is_some();
    let highlight = beat.target.filter(|_| !navigation).map(|target| {
        // A click's box goes once the page reacts; a field's stays.
        let until = if clicked { swap.1 + 0.3 } else { f64::INFINITY };
        (target, MOVE * 0.5, until)
    });
    let mut settle = end.max(MOVE);
    if let Some((at, _)) = press {
        settle = settle.max(at + RIPPLE);
    }
    if let Some(at) = key_at {
        settle = settle.max(at + KEY_BADGE);
    }
    if let Some((_, _, until)) = highlight
        && until.is_finite()
    {
        settle = settle.max(until + 0.2);
    }
    let motion = Motion {
        camera: camera_track,
        cursor: cursor_track,
        press,
        swap: (!navigation).then_some(swap),
        typing,
        highlight,
        key_at,
    };
    (motion, settle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Size = Size {
        width: 1280.0,
        height: 720.0,
    };

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn inside_picture(view: Rect, size: Size) -> bool {
        // Along an axis the view is larger than the picture, it is centred instead.
        let fits = |start: f64, length: f64, limit: f64| {
            if length <= limit + 1e-9 {
                start >= -1e-9 && start + length <= limit + 1e-9
            } else {
                (start + length / 2.0 - limit / 2.0).abs() < 1e-9
            }
        };
        fits(view.x, view.width, size.width) && fits(view.y, view.height, size.height)
    }

    #[test]
    fn the_zoom_holds_the_target_and_stays_inside_the_picture() {
        let sizes = [
            HD,
            Size {
                width: 800.0,
                height: 450.0,
            },
            Size {
                width: 1280.0,
                height: 800.0,
            },
            Size {
                width: 390.0,
                height: 844.0,
            },
        ];
        // Targets everywhere, of every size, some partly off the picture.
        let mut checked = 0;
        for size in sizes {
            for &(fx, fy) in &[
                (0.0, 0.0),
                (0.5, 0.5),
                (0.97, 0.02),
                (0.1, 0.95),
                (0.99, 0.97),
            ] {
                for &(w, h) in &[(4.0, 4.0), (137.7, 36.3), (600.0, 400.0), (2000.0, 30.0)] {
                    let target = rect(fx * size.width - w / 2.0, fy * size.height, w, h);
                    let view = focus(target, size);
                    assert!(inside_picture(view, size), "{view:?} in {size:?}");
                    let visible = intersect(target, size).expect("partly inside");
                    assert!(contains(view, visible), "{view:?} misses {visible:?}");
                    assert!((view.width / view.height - ASPECT).abs() < 1e-9);
                    assert!(view.width >= full_view(size).width / MAX_ZOOM - 1e-9);
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 80);
    }

    #[test]
    fn a_small_target_is_zoomed_in_and_a_large_one_is_not() {
        let button = focus(rect(1106.3, 28.0, 137.7, 36.3), HD);
        assert!((full_view(HD).width / button.width - MAX_ZOOM).abs() < 1e-9);
        assert_eq!(
            button.x + button.width,
            1280.0,
            "moved inside at the right edge"
        );
        assert_eq!(button.y, 0.0);
        let dialog = focus(rect(340.0, 100.0, 600.0, 500.0), HD);
        assert_eq!(dialog, full_view(HD));
    }

    #[test]
    fn a_picture_of_another_shape_is_centred() {
        let tall = Size {
            width: 390.0,
            height: 844.0,
        };
        let view = full_view(tall);
        assert_eq!(view.height, 844.0);
        assert!((view.x + view.width / 2.0 - 195.0).abs() < 1e-9);
    }

    fn click(target: Rect, point: Point) -> Shot {
        Shot::Step(Beat {
            kind: ActionKind::Click,
            size: HD,
            target: Some(target),
            point: Some(point),
            changed: None,
            typed: 0,
        })
    }

    #[test]
    fn scenes_follow_their_narration_and_start_on_frames() {
        let button = rect(1106.0, 28.0, 138.0, 36.0);
        let shots = [
            Shot::Card { min: 3.0 },
            click(button, Point { x: 1175.0, y: 46.0 }),
            click(button, Point { x: 1175.0, y: 46.0 }),
            Shot::Card { min: 2.5 },
        ];
        let scenes = build(&shots, &[4.0, 0.0, 6.2, 0.0]);
        // A card at least its minimum, or its narration with the pauses around it.
        assert!((scenes[0].duration - (SPEECH_DELAY + 4.0 + TAIL)).abs() < 0.04);
        // A silent step lasts its animation and a hold.
        assert!(scenes[1].duration >= scenes[1].settle + HOLD - 1e-9);
        assert!(scenes[1].duration < 3.0);
        // A long narration stretches the step.
        assert!(scenes[2].duration >= SPEECH_DELAY + 6.2 + TAIL - 1e-9);
        assert_eq!(scenes[3].duration, 2.5);
        for pair in scenes.windows(2) {
            assert!((pair[0].start + pair[0].duration - pair[1].start).abs() < 1e-9);
        }
        for scene in &scenes {
            let frames = scene.start * f64::from(FPS);
            assert!((frames - frames.round()).abs() < 1e-6, "{}", scene.start);
        }
        assert_eq!(scenes[2].speech_at, Some(scenes[2].start + SPEECH_DELAY));
        assert_eq!(scenes[1].speech_at, None);
    }

    #[test]
    fn the_cursor_moves_from_the_last_click_to_the_next() {
        let first = Point { x: 100.0, y: 600.0 };
        let second = Point { x: 900.0, y: 80.0 };
        let shots = [
            click(rect(60.0, 580.0, 80.0, 40.0), first),
            click(rect(850.0, 60.0, 100.0, 40.0), second),
        ];
        let scenes = build(&shots, &[0.0, 0.0]);
        let motion = scenes[1].motion.as_ref().expect("a step");
        let cursor = motion.cursor.as_ref().expect("a cursor");
        assert_eq!(cursor.at(0.0), first);
        assert_eq!(cursor.at(MOVE), second);
        assert_eq!(cursor.at(10.0), second);
        // Eased: slow at both ends, along the straight line.
        let early = cursor.at(MOVE * 0.1);
        let middle = cursor.at(MOVE * 0.5);
        assert!((early.x - first.x) < (second.x - first.x) * 0.05);
        assert!((middle.x - 500.0).abs() < 1e-6 && (middle.y - 340.0).abs() < 1e-6);
        // The click lands where the cursor arrives, after it arrives.
        assert_eq!(motion.press, Some((MOVE, second)));
        // The camera ends on the target, which it holds.
        let view = motion.camera.at(MOVE);
        assert!(contains(view, rect(850.0, 60.0, 100.0, 40.0)));
    }

    #[test]
    fn the_camera_moves_out_to_show_a_change_out_of_view() {
        let button = rect(1106.0, 28.0, 138.0, 36.0);
        let dialog = rect(340.0, 120.0, 600.0, 480.0);
        let shot = Shot::Step(Beat {
            changed: Some(dialog),
            ..match click(button, Point { x: 1175.0, y: 46.0 }) {
                Shot::Step(beat) => beat,
                Shot::Card { .. } => unreachable!(),
            }
        });
        let scenes = build(&[shot], &[0.0]);
        let motion = scenes[0].motion.as_ref().expect("a step");
        let end = motion.camera.at(scenes[0].duration);
        assert!(contains(end, dialog) && contains(end, button));
        assert!(scenes[0].settle >= motion.camera.end());
    }

    #[test]
    fn typing_runs_after_the_move_and_before_the_swap() {
        let field = rect(400.0, 300.0, 300.0, 36.0);
        let shot = Shot::Step(Beat {
            kind: ActionKind::Fill,
            size: HD,
            target: Some(field),
            point: None,
            changed: None,
            typed: 18,
        });
        let scenes = build(&[shot], &[0.0]);
        let motion = scenes[0].motion.as_ref().expect("a step");
        let (from, to) = motion.typing.expect("typing");
        let (swap, _) = motion.swap.expect("a swap");
        assert!(from >= MOVE && to > from && swap >= to);
        assert!((to - from - 18.0 * 0.06).abs() < 1e-9);
        assert_eq!(motion.press, None);
        // The field's box stays for the whole scene.
        assert_eq!(
            motion.highlight.map(|(_, _, until)| until),
            Some(f64::INFINITY)
        );
    }

    #[test]
    fn a_navigation_shows_the_whole_page_without_moving_the_cursor() {
        let shot = Shot::Step(Beat {
            kind: ActionKind::Navigate,
            size: HD,
            target: None,
            point: None,
            changed: None,
            typed: 0,
        });
        let scenes = build(&[shot], &[2.0]);
        let motion = scenes[0].motion.as_ref().expect("a step");
        assert_eq!(motion.camera.at(5.0), full_view(HD));
        assert!(motion.cursor.is_none() && motion.swap.is_none());
    }
}
