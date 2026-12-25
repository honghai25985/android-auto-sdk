//! Which key of the video window is which key of a head unit.
//!
//! Responsibilities: the names of the window keys, the keys that are held and
//! hiding the auto-repeat of the keyboard.
//!
//! Does not own: reading the window (see `display`) or sending keys.
//!
//! Dependencies: `aa-core` and `aa-platform` types.
//!
//! Constraints: pure, no `GStreamer`.

use std::time::{Duration, Instant};

use aa_core::Key;
use aa_platform::KeySample;

/// How long a release is held back. A keyboard repeats a held key as a release
/// followed at once by a press, which must not reach the phone. Project
/// default: longer than the gap between the two of a repeat, and short enough
/// not to be felt. It hides the repeat on X11 (TC-928).
const REPEAT_GAP: Duration = Duration::from_millis(20);

/// The keys that the window can give, to offer to the phone with
/// [`Service::with_keys`](aa_core::Service::with_keys).
///
/// Satisfies: F-14
pub const WINDOW_KEYS: &[Key] = &[
    Key::Home,
    Key::Back,
    Key::Up,
    Key::Down,
    Key::Left,
    Key::Right,
    Key::Select,
    Key::PlayPause,
    Key::Next,
    Key::Previous,
    Key::Rotary,
];

/// Returns the key with the window name `name`, which is that of the X11 key
/// symbol.
fn named(name: &str) -> Option<Key> {
    Some(match name {
        "Home" => Key::Home,
        "Escape" => Key::Back,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Return" => Key::Select,
        "space" => Key::PlayPause,
        "n" => Key::Next,
        "p" => Key::Previous,
        _ => return None,
    })
}

/// Turns presses and releases of window keys into head unit events. The
/// brackets `[` and `]` turn the knob one step back and on.
///
/// Plain data; `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_adapter_gstreamer::KeyTracker;
/// use aa_platform::KeySample;
///
/// let mut keys = KeyTracker::default();
/// let turn = keys.handle("bracketright", true, std::time::Instant::now());
/// assert_eq!(turn, Some(KeySample::Rotary(1)));
/// ```
///
/// Satisfies: F-14, DS-11
#[derive(Debug, Default)]
pub struct KeyTracker {
    /// The keys that are down.
    held: Vec<Key>,
    /// Releases that are held back, with their time.
    released: Vec<(Key, Instant)>,
}

impl KeyTracker {
    /// Takes the press (`down`) or release at `now` of the window key `name`
    /// and returns what it means at once: a new press or a turn of the knob. A
    /// release is returned by [`due`](Self::due) later.
    ///
    /// Satisfies: F-14
    pub fn handle(&mut self, name: &str, down: bool, now: Instant) -> Option<KeySample> {
        let turn = match name {
            "bracketleft" => Some(-1),
            "bracketright" => Some(1),
            _ => None,
        };
        if let Some(steps) = turn {
            return down.then_some(KeySample::Rotary(steps));
        }
        let key = named(name)?;
        let held = self.held.contains(&key);
        let waiting = self.released.iter().position(|&(other, _)| other == key);
        if !down {
            if held && waiting.is_none() {
                self.released.push((key, now));
            }
            return None;
        }
        if let Some(index) = waiting {
            self.released.remove(index);
        }
        if held {
            return None;
        }
        self.held.push(key);
        Some(KeySample::Key { key, down })
    }

    /// Returns, at `now`, the releases that no press followed in time.
    ///
    /// Satisfies: F-14
    pub fn due(&mut self, now: Instant) -> Vec<KeySample> {
        let mut releases = Vec::new();
        self.released.retain(|&(key, at)| {
            let wait = now.saturating_duration_since(at) < REPEAT_GAP;
            if !wait {
                releases.push(key);
            }
            wait
        });
        self.held.retain(|key| !releases.contains(key));
        releases.into_iter().map(release).collect()
    }

    /// Returns the releases of the keys that are down, and forgets them. For
    /// when a release may have been lost.
    ///
    /// Satisfies: F-14, Q-02
    pub fn release_all(&mut self) -> Vec<KeySample> {
        self.released.clear();
        self.held.drain(..).map(release).collect()
    }
}

/// Returns the release of `key`.
fn release(key: Key) -> KeySample {
    KeySample::Key { key, down: false }
}
