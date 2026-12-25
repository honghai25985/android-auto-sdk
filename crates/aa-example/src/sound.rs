//! The sound of the phone: its three streams and how loud media is.
//!
//! Responsibilities: passing audio to the output of its stream, and lowering
//! media while the phone speaks.
//!
//! Does not own: the outputs (see `aa-adapter-gstreamer`) or the session.
//!
//! Dependencies: `aa-core`, `aa-platform`.
//!
//! Constraints: no method blocks.

use aa_core::{AudioFocus, AudioStream, Event};
use aa_platform::AudioOutput;

/// Loudness of media while the phone speaks, of 1. LIVI's level in
/// `bridge.rs` at `85a9bd2`.
const DUCKED_VOLUME: f64 = 0.2;

/// The outputs of the three streams.
pub(crate) struct Sound {
    /// Plays music and other media.
    media: Box<dyn AudioOutput>,
    /// Plays spoken guidance.
    speech: Box<dyn AudioOutput>,
    /// Plays system sounds.
    system: Box<dyn AudioOutput>,
    /// Whether the speech stream runs.
    speaking: bool,
    /// Whether the phone holds the focus that lets other sound go on quietly.
    ducking: bool,
    /// Whether an output has failed; nothing is played from then on.
    broken: bool,
}

impl Sound {
    /// Returns the sound with an output for each stream.
    #[cfg_attr(
        not(feature = "gstreamer"),
        allow(dead_code, reason = "only a build with speakers makes it")
    )]
    pub(crate) fn new(
        media: Box<dyn AudioOutput>,
        speech: Box<dyn AudioOutput>,
        system: Box<dyn AudioOutput>,
    ) -> Self {
        Self {
            media,
            speech,
            system,
            speaking: false,
            ducking: false,
            broken: false,
        }
    }

    /// Plays the audio of `event` and follows what it says about the loudness
    /// of media. A failure of an output is printed once and ends the sound.
    pub(crate) fn handle(&mut self, event: &Event) {
        match *event {
            Event::AudioData {
                stream, ref data, ..
            } => return self.play(stream, data),
            Event::AudioStarted {
                stream: AudioStream::Speech,
                ..
            } => self.speaking = true,
            Event::AudioStopped {
                stream: AudioStream::Speech,
                ..
            } => self.speaking = false,
            Event::AudioFocusChanged { focus } => self.ducking = focus == AudioFocus::MayDuck,
            Event::Closed(_) => return self.reset(),
            _ => return,
        }
        self.set_loudness();
    }

    /// Forgets the phone's state, for a new session.
    pub(crate) fn reset(&mut self) {
        self.speaking = false;
        self.ducking = false;
        self.set_loudness();
    }

    /// Sets the loudness of media.
    fn set_loudness(&mut self) {
        let lowered = self.speaking || self.ducking;
        self.media
            .set_volume(if lowered { DUCKED_VOLUME } else { 1.0 });
    }

    /// Plays `data` on the output of `stream`.
    fn play(&mut self, stream: AudioStream, data: &[u8]) {
        if self.broken {
            return;
        }
        let output = match stream {
            AudioStream::Media => &mut self.media,
            AudioStream::Speech => &mut self.speech,
            // Also a stream that this application does not know.
            _ => &mut self.system,
        };
        // shortcut(#46): a failed output is not opened again.
        if let Err(error) = output.push(data) {
            eprintln!("{error}; no sound from now on");
            self.broken = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use aa_core::CloseReason;
    use aa_platform::AudioError;

    use super::*;

    /// What a stand-in output was told.
    #[derive(Default)]
    struct Heard {
        /// The samples pushed.
        samples: Vec<u8>,
        /// The last volume set.
        volume: Option<f64>,
        /// Whether pushing fails.
        fails: bool,
        /// Calls of `push`.
        pushes: u32,
    }

    /// A stand-in output that the test can still read.
    struct FakeOutput(Rc<RefCell<Heard>>);

    impl AudioOutput for FakeOutput {
        /// Keeps the samples.
        ///
        /// # Errors
        ///
        /// If the test asked for it.
        fn push(&mut self, samples: &[u8]) -> Result<(), AudioError> {
            let mut heard = self.0.borrow_mut();
            heard.pushes += 1;
            if heard.fails {
                return Err(AudioError("gone".to_owned()));
            }
            heard.samples.extend_from_slice(samples);
            Ok(())
        }

        /// Keeps the volume.
        fn set_volume(&mut self, volume: f64) {
            self.0.borrow_mut().volume = Some(volume);
        }
    }

    /// Returns the sound over stand-ins, and what each was told: media, speech
    /// and system.
    fn sound() -> (Sound, [Rc<RefCell<Heard>>; 3]) {
        let heard: [Rc<RefCell<Heard>>; 3] = Default::default();
        let [media, speech, system] = heard.clone().map(|h| Box::new(FakeOutput(h)));
        (Sound::new(media, speech, system), heard)
    }

    /// Returns audio `data` of `stream`.
    fn audio(stream: AudioStream, data: &[u8]) -> Event {
        Event::AudioData {
            channel: 4,
            stream,
            timestamp_us: None,
            data: data.to_vec(),
        }
    }

    /// Each stream is played on its own output, and a failure ends the sound.
    ///
    /// Test case: TC-244
    /// Verifies: F-11
    #[test]
    fn streams_are_played_on_their_outputs() {
        let (mut sound, heard) = sound();
        sound.handle(&audio(AudioStream::Media, b"m"));
        sound.handle(&audio(AudioStream::Speech, b"s"));
        sound.handle(&audio(AudioStream::System, b"y"));
        let samples: Vec<_> = heard.iter().map(|h| h.borrow().samples.clone()).collect();
        assert_eq!(samples, [b"m", b"s", b"y"]);
        heard[0].borrow_mut().fails = true;
        sound.handle(&audio(AudioStream::Media, b"m"));
        sound.handle(&audio(AudioStream::Media, b"m"));
        assert_eq!(heard[0].borrow().pushes, 2);
    }

    /// Media is lowered while speech runs or the phone may be talked over, and
    /// comes back afterwards, also when the session ends.
    ///
    /// Test case: TC-245
    /// Verifies: F-11
    #[test]
    fn media_is_lowered_while_the_phone_speaks() {
        let (mut sound, heard) = sound();
        let volume = || heard[0].borrow().volume;
        let speech = AudioStream::Speech;
        sound.handle(&Event::AudioStarted {
            channel: 5,
            stream: speech,
        });
        assert_eq!(volume(), Some(DUCKED_VOLUME));
        sound.handle(&Event::AudioStopped {
            channel: 5,
            stream: speech,
        });
        assert_eq!(volume(), Some(1.0));
        for (focus, expected) in [
            (AudioFocus::MayDuck, DUCKED_VOLUME),
            (AudioFocus::Released, 1.0),
            (AudioFocus::MayDuck, DUCKED_VOLUME),
        ] {
            sound.handle(&Event::AudioFocusChanged { focus });
            assert_eq!(volume(), Some(expected), "{focus:?}");
        }
        sound.handle(&Event::Closed(CloseReason::Timeout));
        assert_eq!(volume(), Some(1.0));
    }
}
