//! Tests of the touch tracking.
//!
//! Responsibilities: how pointer events of a window become touches.
//!
//! Does not own: `GStreamer` (see `pipeline.rs`).
//!
//! Dependencies: `aa-adapter-gstreamer`, `aa-core`, `aa-platform`.
//!
//! Constraints: no I/O.

use aa_adapter_gstreamer::{PointerEvent, TouchTracker};
use aa_core::{TouchAction, TouchPointer};
use aa_platform::TouchSample;

/// Returns a tracker of an 800 by 480 screen.
fn tracker() -> TouchTracker {
    TouchTracker::new(800, 480)
}

/// Returns the sample of `action` on pointer `index` of `pointers`, given as
/// ID, x and y.
fn sample(action: TouchAction, index: usize, pointers: &[(u32, u16, u16)]) -> TouchSample {
    let pointers = pointers
        .iter()
        .map(|&(id, x, y)| TouchPointer::new(id, x, y))
        .collect();
    TouchSample::new(action, index, pointers)
}

/// A press, a move and a release of the mouse are one finger; a move without a
/// press is nothing.
///
/// Test case: TC-200
/// Verifies: F-09
#[test]
fn mouse_is_one_finger() {
    let mut tracker = tracker();
    assert_eq!(
        tracker.handle(PointerEvent::MouseMove { x: 1.0, y: 1.0 }),
        []
    );
    assert_eq!(
        tracker.handle(PointerEvent::MousePress { x: 10.4, y: 20.0 }),
        [sample(TouchAction::Down, 0, &[(0, 10, 20)])]
    );
    assert_eq!(
        tracker.handle(PointerEvent::MouseMove { x: 11.0, y: 20.0 }),
        [sample(TouchAction::Move, 0, &[(0, 11, 20)])]
    );
    assert_eq!(
        tracker.handle(PointerEvent::MouseRelease { x: 11.0, y: 21.0 }),
        [sample(TouchAction::Up, 0, &[(0, 11, 21)])]
    );
}

/// Fingers get small numbers that stay while they touch, whatever numbers the
/// window system uses.
///
/// Test case: TC-201
/// Verifies: F-09
#[test]
fn fingers_are_numbered_while_they_touch() {
    let mut tracker = tracker();
    let down = |id| PointerEvent::Down { id, x: 1.0, y: 1.0 };
    let up = |id| PointerEvent::Up { id, x: 2.0, y: 2.0 };
    assert_eq!(
        tracker.handle(down(900)),
        [sample(TouchAction::Down, 0, &[(0, 1, 1)])]
    );
    assert_eq!(
        tracker.handle(down(901)),
        [sample(TouchAction::PointerDown, 1, &[(0, 1, 1), (1, 1, 1)])]
    );
    assert_eq!(
        tracker.handle(up(900)),
        [sample(TouchAction::PointerUp, 0, &[(0, 2, 2), (1, 1, 1)])]
    );
    // The freed number is used again.
    assert_eq!(
        tracker.handle(down(902)),
        [sample(TouchAction::PointerDown, 1, &[(1, 1, 1), (0, 1, 1)])]
    );
    assert_eq!(tracker.handle(up(5)), []);
}

/// A touch that begins outside the video is ignored; one that leaves it stays
/// at the edge.
///
/// Test case: TC-202
/// Verifies: F-09, Q-01
#[test]
fn positions_stay_on_the_screen() {
    let mut tracker = tracker();
    for (x, y) in [(-1.0, 0.0), (800.0, 0.0), (0.0, 480.0), (f64::NAN, 0.0)] {
        assert_eq!(tracker.handle(PointerEvent::MousePress { x, y }), []);
    }
    tracker.handle(PointerEvent::MousePress { x: 1.0, y: 1.0 });
    assert_eq!(
        tracker.handle(PointerEvent::MouseMove { x: 900.0, y: -5.0 }),
        [sample(TouchAction::Move, 0, &[(0, 799, 0)])]
    );
}

/// No more than ten fingers are followed.
///
/// Test case: TC-203
/// Verifies: F-09, Q-02
#[test]
fn an_eleventh_finger_is_ignored() {
    let mut tracker = tracker();
    for id in 0..10 {
        assert_eq!(
            tracker
                .handle(PointerEvent::Down { id, x: 1.0, y: 1.0 })
                .len(),
            1
        );
    }
    assert_eq!(
        tracker.handle(PointerEvent::Down {
            id: 10,
            x: 1.0,
            y: 1.0
        }),
        []
    );
}

/// A touchscreen also moves the mouse pointer; only the touch counts, even if
/// the mouse press arrives first.
///
/// Test case: TC-204
/// Verifies: F-09
#[test]
fn mouse_that_follows_a_finger_is_ignored() {
    let mut tracker = tracker();
    tracker.handle(PointerEvent::MousePress { x: 1.0, y: 1.0 });
    assert_eq!(
        tracker.handle(PointerEvent::Down {
            id: 7,
            x: 1.0,
            y: 1.0
        }),
        []
    );
    assert_eq!(
        tracker.handle(PointerEvent::MouseMove { x: 9.0, y: 9.0 }),
        []
    );
    assert_eq!(
        tracker.handle(PointerEvent::MouseRelease { x: 9.0, y: 9.0 }),
        []
    );
    assert_eq!(
        tracker.handle(PointerEvent::Up {
            id: 7,
            x: 2.0,
            y: 2.0
        }),
        [sample(TouchAction::Up, 0, &[(0, 2, 2)])]
    );
    assert_eq!(
        tracker.handle(PointerEvent::MousePress { x: 1.0, y: 1.0 }),
        []
    );
}

/// A cancelled touch releases every finger, so that none stays pressed.
///
/// Test case: TC-205
/// Verifies: F-09
#[test]
fn cancel_releases_every_finger() {
    let mut tracker = tracker();
    for id in 0..2 {
        tracker.handle(PointerEvent::Down { id, x: 1.0, y: 1.0 });
    }
    assert_eq!(
        tracker.handle(PointerEvent::Cancel),
        [
            sample(TouchAction::PointerUp, 1, &[(0, 1, 1), (1, 1, 1)]),
            sample(TouchAction::Up, 0, &[(0, 1, 1)]),
        ]
    );
    assert_eq!(tracker.handle(PointerEvent::Cancel), []);
}
