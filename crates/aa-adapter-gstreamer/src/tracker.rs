//! Turns the pointer events of a window into touches.
//!
//! Responsibilities: which fingers are down, their numbers and positions, and
//! the touch each event makes.
//!
//! Does not own: reading events (see `display`) or sending touches.
//!
//! Dependencies: `aa-core`, `aa-platform`.
//!
//! Constraints: no I/O; at most ten fingers.

use aa_core::{TouchAction, TouchPointer};
use aa_platform::TouchSample;

/// Most fingers that are followed, as `Engine::send_touch` accepts.
const MAX_FINGERS: usize = 10;

/// One event of a window, with `x` and `y` in pixels of the video, which may
/// lie outside it.
///
/// Satisfies: F-09, DS-11
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerEvent {
    /// The first mouse button was pressed.
    MousePress {
        /// Pixels from the left.
        x: f64,
        /// Pixels from the top.
        y: f64,
    },
    /// The mouse moved.
    MouseMove {
        /// Pixels from the left.
        x: f64,
        /// Pixels from the top.
        y: f64,
    },
    /// The first mouse button was released.
    MouseRelease {
        /// Pixels from the left.
        x: f64,
        /// Pixels from the top.
        y: f64,
    },
    /// A finger touched.
    Down {
        /// Number the window system gives the finger.
        id: u32,
        /// Pixels from the left.
        x: f64,
        /// Pixels from the top.
        y: f64,
    },
    /// A finger moved.
    Move {
        /// As in [`Down`](Self::Down).
        id: u32,
        /// Pixels from the left.
        x: f64,
        /// Pixels from the top.
        y: f64,
    },
    /// A finger left.
    Up {
        /// As in [`Down`](Self::Down).
        id: u32,
        /// Pixels from the left.
        x: f64,
        /// Pixels from the top.
        y: f64,
    },
    /// The window system took the touch away.
    Cancel,
}

/// Where a finger comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The mouse.
    Mouse,
    /// A finger on a touchscreen, by the window system's number.
    Finger(u32),
}

/// The fingers that are down on a screen.
///
/// Owns its state; `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_adapter_gstreamer::{PointerEvent, TouchTracker};
///
/// let mut tracker = TouchTracker::new(800, 480);
/// let touches = tracker.handle(PointerEvent::MousePress { x: 1.0, y: 2.0 });
/// assert_eq!(touches.len(), 1);
/// ```
///
/// Satisfies: F-09, DS-11
pub struct TouchTracker {
    /// Width of the video, in pixels.
    width: u16,
    /// Height of the video, in pixels.
    height: u16,
    /// Each finger's source and state, in the order they touched.
    down: Vec<(Source, TouchPointer)>,
    /// Whether a touchscreen has been seen. Its touches also move the mouse
    /// pointer, which then must not count.
    touchscreen: bool,
}

impl TouchTracker {
    /// Returns a tracker of a video of `width` by `height` pixels, both above
    /// 0.
    ///
    /// Satisfies: F-09
    #[must_use]
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            down: Vec::new(),
            touchscreen: false,
        }
    }

    /// Returns the touches that `event` makes, in order; often none or one.
    /// May allocate.
    ///
    /// Satisfies: F-09, Q-01, Q-02, DS-11
    pub fn handle(&mut self, event: PointerEvent) -> Vec<TouchSample> {
        let mouse = matches!(
            event,
            PointerEvent::MousePress { .. }
                | PointerEvent::MouseMove { .. }
                | PointerEvent::MouseRelease { .. }
        );
        if mouse && self.touchscreen {
            return Vec::new();
        }
        let touch = match event {
            PointerEvent::MousePress { x, y } => self.press(Source::Mouse, x, y),
            PointerEvent::Down { id, x, y } => self.press(Source::Finger(id), x, y),
            PointerEvent::MouseMove { x, y } => self.change(Source::Mouse, x, y),
            PointerEvent::Move { id, x, y } => self.change(Source::Finger(id), x, y),
            PointerEvent::MouseRelease { x, y } => self.release(Source::Mouse, x, y),
            PointerEvent::Up { id, x, y } => self.release(Source::Finger(id), x, y),
            PointerEvent::Cancel => return self.release_all(),
        };
        touch.into_iter().collect()
    }

    /// Adds a finger that touched at `x`, `y`.
    fn press(&mut self, source: Source, x: f64, y: f64) -> Option<TouchSample> {
        if source != Source::Mouse {
            self.touchscreen = true;
            // The mouse press that came first was this finger.
            if let Some(mouse) = self.down.iter_mut().find(|f| f.0 == Source::Mouse) {
                mouse.0 = source;
                return None;
            }
        }
        let inside = |v: f64, size: u16| (0.0..f64::from(size)).contains(&v);
        if !inside(x, self.width) || !inside(y, self.height) || self.down.len() >= MAX_FINGERS {
            return None;
        }
        if self.down.iter().any(|finger| finger.0 == source) {
            return self.change(source, x, y);
        }
        // The lowest number that no finger has.
        let id = (0..=self.down.len())
            .filter_map(|id| u32::try_from(id).ok())
            .find(|id| self.down.iter().all(|finger| finger.1.id != *id))?;
        self.down.push((source, self.pointer(id, x, y)));
        let action = if self.down.len() == 1 {
            TouchAction::Down
        } else {
            TouchAction::PointerDown
        };
        Some(self.sample(action, self.down.len() - 1))
    }

    /// Moves the finger of `source`, if it is down.
    fn change(&mut self, source: Source, x: f64, y: f64) -> Option<TouchSample> {
        let index = self.down.iter().position(|finger| finger.0 == source)?;
        self.down[index].1 = self.pointer(self.down[index].1.id, x, y);
        Some(self.sample(TouchAction::Move, index))
    }

    /// Removes the finger of `source`, if it is down.
    fn release(&mut self, source: Source, x: f64, y: f64) -> Option<TouchSample> {
        let index = self.down.iter().position(|finger| finger.0 == source)?;
        self.down[index].1 = self.pointer(self.down[index].1.id, x, y);
        Some(self.lift(index))
    }

    /// Removes every finger, the last one first.
    fn release_all(&mut self) -> Vec<TouchSample> {
        std::iter::from_fn(|| {
            let index = self.down.len().checked_sub(1)?;
            Some(self.lift(index))
        })
        .collect()
    }

    /// Returns the touch that lifts the finger at `index` and removes it.
    fn lift(&mut self, index: usize) -> TouchSample {
        let action = if self.down.len() == 1 {
            TouchAction::Up
        } else {
            TouchAction::PointerUp
        };
        let sample = self.sample(action, index);
        self.down.remove(index);
        sample
    }

    /// Returns the finger `id` at the pixel of the video nearest to `x`, `y`.
    fn pointer(&self, id: u32, x: f64, y: f64) -> TouchPointer {
        TouchPointer::new(id, pixel(x, self.width), pixel(y, self.height))
    }

    /// Returns `action` on the finger at `index` with every finger that is down.
    fn sample(&self, action: TouchAction, index: usize) -> TouchSample {
        let pointers = self.down.iter().map(|finger| finger.1).collect();
        TouchSample::new(action, index, pointers)
    }
}

/// Returns `position` as a pixel of an axis of `size` pixels, at its edge if it
/// lies outside.
fn pixel(position: f64, size: u16) -> u16 {
    let last = f64::from(size.saturating_sub(1));
    // Not `clamp`, so that a NaN becomes 0.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is between 0 and a u16"
    )]
    let pixel = position.max(0.0).min(last) as u16;
    pixel
}
