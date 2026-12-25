//! A phone that projects: it opens the video and touch channels, sends one
//! stream of pictures and reports the touches and keys it receives.
//!
//! Responsibilities: the video and input messages of the phone.
//!
//! Does not own: when pictures are due (see [`serve`](crate::serve)) or
//! showing them.
//!
//! Dependencies: `prost`, the parent module.
//!
//! Constraints: the channels are those of the example application, 2 for video
//! and 3 for touch; it does not wait for acknowledgements.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa`), openauto at `aa90412` (`VideoService.cpp` and
//! `InputService.cpp`) and aasdk at `046b3b3`.

use prost::Message as _;

use crate::{FakeError, FakePhone};

/// Channel of the video service of the head unit.
const VIDEO_CHANNEL: u8 = 2;
/// Channel of the touch service of the head unit.
const TOUCH_CHANNEL: u8 = 3;
/// Message ID of a channel open response (LIVI; unverified).
const CHANNEL_OPEN_RESPONSE: u16 = 8;
/// Message ID of a piece of video with its time (LIVI; unverified).
const VIDEO_DATA: u16 = 0;
/// Message ID that sets the video up (LIVI; unverified).
const VIDEO_SETUP: u16 = 0x8000;
/// Message ID that starts the video (LIVI; unverified).
const VIDEO_START: u16 = 0x8001;
/// Message ID of the head unit's answer to the setup (LIVI; unverified).
const VIDEO_CONFIG: u16 = 0x8003;
/// Message ID of an input report (LIVI; unverified).
const INPUT_REPORT: u16 = 0x8001;
/// Body of the setup: protobuf field 1, the codec, is 3 for H.264.
const SETUP_H264: [u8; 2] = [0x08, 0x03];
/// Body of the start: session 1 (field 1), configuration 0 (field 2).
const START_SESSION: [u8; 4] = [0x08, 0x01, 0x10, 0x00];
/// Time between two pictures, in microseconds: 30 a second.
pub(crate) const PICTURE_US: u64 = 33_333;
/// The start of an access unit delimiter, a NAL unit of type 9.
const DELIMITER: [u8; 4] = [0, 0, 1, 9];

/// What an input report says.
#[derive(Clone, PartialEq, prost::Message)]
struct Report {
    /// The touch, field 3.
    #[prost(message, optional, tag = "3")]
    touch: Option<Touch>,
    /// Keys, field 4.
    #[prost(message, optional, tag = "4")]
    keys: Option<Keys>,
    /// Turns of the knob, field 6.
    #[prost(message, optional, tag = "6")]
    turns: Option<Turns>,
}

/// The keys of a report.
#[derive(Clone, PartialEq, prost::Message)]
struct Keys {
    /// Each press or release.
    #[prost(message, repeated, tag = "1")]
    events: Vec<KeyEvent>,
}

/// A key that was pressed or released.
#[derive(Clone, PartialEq, prost::Message)]
struct KeyEvent {
    /// Key code.
    #[prost(uint32, required, tag = "1")]
    code: u32,
    /// Whether it is now down.
    #[prost(bool, required, tag = "2")]
    down: bool,
}

/// The turns of a report.
#[derive(Clone, PartialEq, prost::Message)]
struct Turns {
    /// Each turn.
    #[prost(message, repeated, tag = "1")]
    events: Vec<Turn>,
}

/// A turn of a knob.
#[derive(Clone, PartialEq, prost::Message)]
struct Turn {
    /// Steps, positive clockwise.
    #[prost(int32, required, tag = "2")]
    delta: i32,
}

/// The fingers after one change.
#[derive(Clone, PartialEq, prost::Message)]
struct Touch {
    /// Every finger on the screen.
    #[prost(message, repeated, tag = "1")]
    pointers: Vec<Pointer>,
    /// What happened.
    #[prost(int32, optional, tag = "3")]
    action: Option<i32>,
}

/// One finger.
#[derive(Clone, PartialEq, prost::Message)]
struct Pointer {
    /// Pixels from the left.
    #[prost(uint32, tag = "1")]
    x: u32,
    /// Pixels from the top.
    #[prost(uint32, tag = "2")]
    y: u32,
    /// Number of the finger.
    #[prost(uint32, tag = "3")]
    id: u32,
}

/// What a projecting phone holds.
pub(crate) struct Projection {
    /// The pictures of the stream, sent in turn for ever.
    pictures: Vec<Vec<u8>>,
    /// Pictures sent so far.
    sent: u64,
    /// Whether the video has started.
    started: bool,
    /// Told each input.
    received: Box<dyn FnMut(String) + Send>,
}

impl FakePhone {
    /// Has the phone project `stream` once it knows the services: H.264 with
    /// start codes and an access unit delimiter before each picture.
    /// `received` is told each input, such as `down 0 at 4,2`, `key 3 down` or
    /// `turn -1`. The head unit
    /// has to offer video on channel 2 and touch on channel 3. A phone of
    /// [`Script::Silent`](crate::Script::Silent) does not project.
    ///
    /// # Errors
    ///
    /// [`FakeError::Video`] if the stream has no delimiter.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_fake_phone::{FakePhone, Script};
    ///
    /// let mut phone = FakePhone::new(Vec::new(), Script::Normal)?;
    /// // An access unit delimiter, as the start of a picture.
    /// phone.project(&[0, 0, 0, 1, 9, 0x10], |touch| println!("{touch}"))?;
    /// # Ok::<(), aa_fake_phone::FakeError>(())
    /// ```
    ///
    /// Satisfies: I-05, DS-03
    pub fn project(
        &mut self,
        stream: &[u8],
        received: impl FnMut(String) + Send + 'static,
    ) -> Result<(), FakeError> {
        let pictures = pictures(stream);
        if pictures.is_empty() {
            return Err(FakeError::Video);
        }
        self.projection = Some(Projection {
            pictures,
            sent: 0,
            started: false,
            received: Box::new(received),
        });
        Ok(())
    }

    /// Returns whether the video has started, so that
    /// [`play`](Self::play) sends pictures.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_fake_phone::{FakePhone, Script};
    ///
    /// let phone = FakePhone::new(Vec::new(), Script::Normal)?;
    /// assert!(!phone.projecting());
    /// # Ok::<(), aa_fake_phone::FakeError>(())
    /// ```
    ///
    /// Satisfies: I-05, DS-03
    #[must_use]
    pub fn projecting(&self) -> bool {
        self.projection.as_ref().is_some_and(|p| p.started)
    }

    /// Queues the next picture, if the video has started.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if it cannot be encrypted or framed.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_fake_phone::{FakePhone, Script};
    ///
    /// let mut phone = FakePhone::new(Vec::new(), Script::Normal)?;
    /// // Nothing to send before the video has started.
    /// phone.play()?;
    /// assert_eq!(phone.poll_transmit(), None);
    /// # Ok::<(), aa_fake_phone::FakeError>(())
    /// ```
    ///
    /// Satisfies: I-05, DS-03
    pub fn play(&mut self) -> Result<(), FakeError> {
        let Some(projection) = self.projection.as_mut().filter(|p| p.started) else {
            return Ok(());
        };
        let time = projection.sent.saturating_mul(PICTURE_US);
        let index = usize::try_from(projection.sent).unwrap_or(0) % projection.pictures.len();
        let mut body = time.to_be_bytes().to_vec();
        body.extend_from_slice(&projection.pictures[index]);
        projection.sent += 1;
        self.send(VIDEO_CHANNEL, VIDEO_DATA, &body)
    }

    /// Takes the next step of projecting after the head unit sent `id` on
    /// `channel`.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if a message cannot be sent.
    pub(crate) fn project_on(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), FakeError> {
        let Some(projection) = &mut self.projection else {
            return Ok(());
        };
        match (channel, id) {
            (VIDEO_CHANNEL, CHANNEL_OPEN_RESPONSE) => {
                self.send(VIDEO_CHANNEL, VIDEO_SETUP, &SETUP_H264)
            }
            (VIDEO_CHANNEL, VIDEO_CONFIG) if !projection.started => {
                projection.started = true;
                self.send(VIDEO_CHANNEL, VIDEO_START, &START_SESSION)
            }
            (TOUCH_CHANNEL, INPUT_REPORT) => {
                if let Ok(report) = Report::decode(body) {
                    for input in describe(&report) {
                        (projection.received)(input);
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Asks to open the channels of projecting, if the phone projects.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if a request cannot be sent.
    pub(crate) fn open_projection(&mut self) -> Result<(), FakeError> {
        if self.projection.is_none() {
            return Ok(());
        }
        self.open_channel(VIDEO_CHANNEL)?;
        self.open_channel(TOUCH_CHANNEL)
    }
}

/// Splits `stream` before each access unit delimiter. Bytes before the first
/// are dropped.
fn pictures(stream: &[u8]) -> Vec<Vec<u8>> {
    let starts: Vec<usize> = (0..stream.len())
        .filter(|&at| {
            stream[at..].len() >= DELIMITER.len()
                && stream[at..at + 3] == DELIMITER[..3]
                && stream[at + 3] & 0x1f == DELIMITER[3]
        })
        // A start code may have a fourth, leading zero.
        .map(|at| {
            if at > 0 && stream[at - 1] == 0 {
                at - 1
            } else {
                at
            }
        })
        .collect();
    let ends = starts.iter().skip(1).copied().chain([stream.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| stream[start..end].to_vec())
        .collect()
}

/// Returns what `report` says in words, one text for a touch, each key and
/// each turn.
fn describe(report: &Report) -> Vec<String> {
    let touch = report.touch.iter().map(describe_touch);
    let keys = report.keys.iter().flat_map(|keys| &keys.events).map(|key| {
        let state = if key.down { "down" } else { "up" };
        format!("key {} {state}", key.code)
    });
    let turns = report.turns.iter().flat_map(|turns| &turns.events);
    let turns = turns.map(|turn| format!("turn {}", turn.delta));
    touch.chain(keys).chain(turns).collect()
}

/// Returns `touch` in words: what happened and where every finger is.
fn describe_touch(touch: &Touch) -> String {
    // The values of the actions of Android's motion events.
    let action = match touch.action {
        Some(0) => "down",
        Some(1) => "up",
        Some(2) => "move",
        Some(5) => "pointer down",
        Some(6) => "pointer up",
        _ => "unknown",
    };
    let fingers: Vec<String> = touch
        .pointers
        .iter()
        .map(|p| format!("{} at {},{}", p.id, p.x, p.y))
        .collect();
    format!("{action} {}", fingers.join(", "))
}
