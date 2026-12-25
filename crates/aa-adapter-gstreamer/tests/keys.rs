//! Tests of the keys of the video window.
//!
//! Responsibilities: which key does what, that no key stays held and that a
//! held key is pressed once.
//!
//! Does not own: reading the window (see `pipeline`).
//!
//! Dependencies: `aa-core` and `aa-platform` types.
//!
//! Constraints: no `GStreamer`, no I/O.

use std::time::{Duration, Instant};

use aa_adapter_gstreamer::{KeyTracker, WINDOW_KEYS};
use aa_core::Key;
use aa_platform::KeySample;

/// Longer than a release is held back.
const LATER: Duration = Duration::from_millis(50);

/// Returns the press or release of `key`.
fn key(key: Key, down: bool) -> KeySample {
    KeySample::Key { key, down }
}

/// Named keys of the window are the keys of a head unit; two of them turn the
/// knob, and others do nothing.
///
/// Test case: TC-274
/// Verifies: F-14
#[test]
fn window_keys_are_head_unit_keys() {
    let mut keys = KeyTracker::default();
    let now = Instant::now();
    for (name, expected) in [
        ("Home", Key::Home),
        ("Escape", Key::Back),
        ("Up", Key::Up),
        ("Down", Key::Down),
        ("Left", Key::Left),
        ("Right", Key::Right),
        ("Return", Key::Select),
        ("space", Key::PlayPause),
        ("n", Key::Next),
        ("p", Key::Previous),
    ] {
        let pressed = keys.handle(name, true, now);
        assert_eq!(pressed, Some(key(expected, true)), "{name}");
        assert_eq!(keys.handle(name, false, now), None, "{name}");
        assert_eq!(keys.due(now + LATER), [key(expected, false)], "{name}");
        assert!(WINDOW_KEYS.contains(&expected), "{name}");
    }
    for (name, expected) in [
        ("bracketleft", Some(KeySample::Rotary(-1))),
        ("bracketright", Some(KeySample::Rotary(1))),
        ("q", None),
    ] {
        assert_eq!(keys.handle(name, true, now), expected, "{name}");
    }
    assert_eq!(keys.handle("bracketright", false, now), None);
    assert!(WINDOW_KEYS.contains(&Key::Rotary));
}

/// The keys that are held are released when their release may have been lost.
///
/// Test case: TC-275
/// Verifies: F-14, Q-02
#[test]
fn held_keys_are_released() {
    let mut keys = KeyTracker::default();
    let now = Instant::now();
    keys.handle("Up", true, now);
    keys.handle("Home", true, now);
    keys.handle("Home", false, now);
    keys.due(now + LATER);
    assert_eq!(keys.release_all(), [key(Key::Up, false)]);
    assert!(keys.release_all().is_empty());
}

/// The auto-repeat of a held key, which comes as releases each followed at
/// once by a press, is one press and one release. A release of a key that was
/// not pressed is nothing.
///
/// Test case: TC-278
/// Verifies: F-14
#[test]
fn a_held_key_is_pressed_once() {
    let mut keys = KeyTracker::default();
    let now = Instant::now();
    assert_eq!(keys.handle("Home", false, now), None);
    assert!(keys.due(now + LATER).is_empty());
    let pressed = keys.handle("Return", true, now);
    assert_eq!(pressed, Some(key(Key::Select, true)));
    let repeat = now + Duration::from_millis(500);
    assert_eq!(keys.handle("Return", false, repeat), None);
    assert!(keys.due(repeat).is_empty());
    assert_eq!(keys.handle("Return", true, repeat), None);
    assert!(keys.due(repeat + LATER).is_empty());
    assert_eq!(keys.handle("Return", false, repeat + LATER), None);
    assert_eq!(keys.due(repeat + LATER + LATER), [key(Key::Select, false)]);
}
