//! Audio playback for the preview panel.
//!
//! [`AudioPlayer`] owns a single rodio [`OutputStream`] + [`Sink`] pair
//! (on non-Linux targets) and exposes the handful of operations the
//! preview panel needs: play a fresh in-memory buffer, toggle pause,
//! stop, query state.  Only one audio clip plays at a time: switching
//! files or clicking Stop wipes the existing sink and reuses the stream.
//!
//! Initialization is lazy and fallible: on machines without a working
//! audio device we silently downgrade to "unavailable" and the preview
//! panel renders a disabled control row instead of crashing the whole
//! app.
//!
//! ## Platform story
//!
//! rodio pulls in cpal, whose backends on Windows and macOS (WASAPI,
//! CoreAudio) need nothing installed. On Linux it plays through ALSA,
//! and its binding crate asks `pkg-config` for the ALSA development
//! package at build time, which SteamOS does not ship. So Linux playback
//! sits behind the `audio` feature: without it a stub reports that
//! playback is not built in, and a plain `cargo build` works anywhere.

/// Returns `true` if `filename` looks like a format our AudioPlayer
/// can decode via rodio: WAV / MP3 / OGG / FLAC.  Used by the preview
/// panel to decide whether to render playback controls.  Kept
/// OS-independent so the UI layer doesn't need cfg-awareness.
pub fn is_audio_filename(filename: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    lower.ends_with(".wav")
        || lower.ends_with(".mp3")
        || lower.ends_with(".ogg")
        || lower.ends_with(".flac")
}

// ── Real implementation: Windows, macOS, and Linux with `audio` ──────────────

#[cfg(any(target_os = "windows", target_os = "macos", feature = "audio"))]
mod imp {
    /// What the status bar says when the player cannot start.
    pub const UNAVAILABLE: &str = "Audio playback unavailable (no output device).";

    use std::io::Cursor;
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::time::{Duration, Instant};

    use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};

    pub struct AudioPlayer {
        _stream: OutputStream,
        stream_handle: OutputStreamHandle,
        sink: Option<Sink>,
        current_label: Option<String>,
        started_at: Option<Instant>,
        paused_at: Option<Instant>,
        paused_accumulated_ms: u128,
    }

    /// A sound that ends early if its decoder panics.
    ///
    /// The decoders are other people's crates. The FLAC one indexes past
    /// its block when a frame has fewer channels than the header says, and
    /// it runs on the sound thread, where a panic ends all playback.
    pub struct Guarded {
        /// `None` once the decoder has panicked: it is not used again.
        sound: Option<Decoder<Cursor<Vec<u8>>>>,
        /// As the file opened. An MP3 may change them from frame to frame, so
        /// the decoder is asked first.
        sample_rate: u32,
        channels: u16,
    }

    impl Iterator for Guarded {
        type Item = i16;

        fn next(&mut self) -> Option<i16> {
            let sound = self.sound.as_mut()?;
            let sample = catch_unwind(AssertUnwindSafe(|| sound.next()));
            if sample.is_err() {
                self.sound = None;
            }
            sample.ok().flatten()
        }
    }

    impl Source for Guarded {
        fn current_frame_len(&self) -> Option<usize> {
            self.sound
                .as_ref()
                .map_or(Some(0), Source::current_frame_len)
        }
        fn channels(&self) -> u16 {
            let now = self.sound.as_ref().map(Source::channels);
            now.filter(|c| *c > 0).unwrap_or(self.channels)
        }
        fn sample_rate(&self) -> u32 {
            let now = self.sound.as_ref().map(Source::sample_rate);
            now.filter(|r| *r > 0).unwrap_or(self.sample_rate)
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    pub fn decode(bytes: Vec<u8>) -> Result<Guarded, String> {
        let sound = catch_unwind(|| Decoder::new(Cursor::new(bytes)))
            .map_err(|_| "decode error: damaged file".to_string())?
            .map_err(|e| format!("decode error: {e}"))?;
        let (sample_rate, channels) = (sound.sample_rate(), sound.channels());
        if sample_rate == 0 || channels == 0 {
            return Err("decode error: no sample rate or channels".into());
        }
        Ok(Guarded {
            sound: Some(sound),
            sample_rate,
            channels,
        })
    }

    impl AudioPlayer {
        pub fn try_new() -> Option<Self> {
            let (stream, stream_handle) = OutputStream::try_default().ok()?;
            Some(AudioPlayer {
                _stream: stream,
                stream_handle,
                sink: None,
                current_label: None,
                started_at: None,
                paused_at: None,
                paused_accumulated_ms: 0,
            })
        }

        pub fn play(&mut self, bytes: Vec<u8>, label: String) -> Result<(), String> {
            self.stop();
            let decoder = decode(bytes)?;
            let sink =
                Sink::try_new(&self.stream_handle).map_err(|e| format!("sink error: {e}"))?;
            sink.append(decoder);
            sink.play();
            self.sink = Some(sink);
            self.current_label = Some(label);
            self.started_at = Some(Instant::now());
            self.paused_at = None;
            self.paused_accumulated_ms = 0;
            Ok(())
        }

        pub fn stop(&mut self) {
            if let Some(sink) = self.sink.take() {
                sink.stop();
            }
            self.current_label = None;
            self.started_at = None;
            self.paused_at = None;
            self.paused_accumulated_ms = 0;
        }

        pub fn toggle_pause(&mut self) {
            let Some(sink) = self.sink.as_ref() else {
                return;
            };
            if sink.is_paused() {
                sink.play();
                if let Some(paused_at) = self.paused_at.take() {
                    self.paused_accumulated_ms += paused_at.elapsed().as_millis();
                }
            } else {
                sink.pause();
                self.paused_at = Some(Instant::now());
            }
        }

        pub fn is_playing(&self) -> bool {
            self.sink
                .as_ref()
                .map(|s| !s.is_paused() && !s.empty())
                .unwrap_or(false)
        }

        pub fn is_paused(&self) -> bool {
            self.sink.as_ref().map(|s| s.is_paused()).unwrap_or(false)
        }

        #[allow(dead_code)]
        pub fn is_finished(&self) -> bool {
            self.sink.as_ref().map(|s| s.empty()).unwrap_or(false)
        }

        pub fn current_label(&self) -> Option<&str> {
            self.current_label.as_deref()
        }

        pub fn elapsed_secs(&self) -> f64 {
            let Some(started) = self.started_at else {
                return 0.0;
            };
            let mut ms = started
                .elapsed()
                .as_millis()
                .saturating_sub(self.paused_accumulated_ms);
            if let Some(paused_at) = self.paused_at {
                ms = ms.saturating_sub(paused_at.elapsed().as_millis());
            }
            ms as f64 / 1000.0
        }
    }
}

// ── Linux stub ───────────────────────────────────────────────────────────────
//
// Same public API as the real impl but every method is a no-op.
// `try_new` returns `None` so the app-level lazy initialiser marks
// playback as permanently unavailable, and the UI renders the same
// control row with every button disabled.

#[cfg(not(any(target_os = "windows", target_os = "macos", feature = "audio")))]
mod imp {
    /// What the status bar says when the player cannot start.
    pub const UNAVAILABLE: &str =
        "Audio playback is not built into this version (build with --features audio).";

    pub struct AudioPlayer {
        _never: (),
    }

    impl AudioPlayer {
        pub fn try_new() -> Option<Self> {
            None
        }

        pub fn play(&mut self, _bytes: Vec<u8>, _label: String) -> Result<(), String> {
            Err("audio playback is not compiled in on this target".into())
        }

        pub fn stop(&mut self) {}
        pub fn toggle_pause(&mut self) {}
        pub fn is_playing(&self) -> bool {
            false
        }
        pub fn is_paused(&self) -> bool {
            false
        }
        #[allow(dead_code)]
        pub fn is_finished(&self) -> bool {
            false
        }
        pub fn current_label(&self) -> Option<&str> {
            None
        }
        pub fn elapsed_secs(&self) -> f64 {
            0.0
        }
    }
}

pub use imp::{AudioPlayer, UNAVAILABLE};

#[cfg(test)]
mod tests {
    use super::*;

    /// A build without playback says so. It used to blame the machine:
    /// "no output device" on a Steam Deck whose sound works.
    #[cfg(not(any(target_os = "windows", target_os = "macos", feature = "audio")))]
    #[test]
    fn a_build_without_playback_does_not_blame_the_sound_device() {
        assert!(AudioPlayer::try_new().is_none());
        assert!(UNAVAILABLE.contains("not built"), "{UNAVAILABLE}");
        assert!(!UNAVAILABLE.contains("device"), "{UNAVAILABLE}");
    }

    /// The Play button was offered for FLAC long before anything decoded it.
    #[cfg(any(target_os = "windows", target_os = "macos", feature = "audio"))]
    #[test]
    fn flac_is_decoded() {
        use rodio::Source;
        assert!(is_audio_filename("Sound/Click.FLAC"));
        let stereo = include_bytes!("testdata/tone_16bit.flac").to_vec();
        let stereo = imp::decode(stereo).expect("16 bit stereo");
        assert_eq!((stereo.sample_rate(), stereo.channels()), (22050, 2));
        assert_eq!(stereo.count(), 2205 * 2);

        let mono = include_bytes!("testdata/tone_24bit.flac").to_vec();
        let mono = imp::decode(mono).expect("24 bit mono");
        assert_eq!((mono.sample_rate(), mono.channels()), (48000, 1));
        let loudest = mono.map(|s| s.unsigned_abs()).max();
        assert!(loudest > Some(1000), "the tone is silent: {loudest:?}");
    }

    /// One short tone in every format the Play button is offered for.
    #[cfg(any(target_os = "windows", target_os = "macos", feature = "audio"))]
    const TONES: [(&str, &[u8]); 5] = [
        ("tone.wav", include_bytes!("testdata/tone.wav")),
        ("tone.mp3", include_bytes!("testdata/tone.mp3")),
        ("tone.ogg", include_bytes!("testdata/tone.ogg")),
        (
            "tone_16bit.flac",
            include_bytes!("testdata/tone_16bit.flac"),
        ),
        (
            "tone_24bit.flac",
            include_bytes!("testdata/tone_24bit.flac"),
        ),
    ];

    #[cfg(any(target_os = "windows", target_os = "macos", feature = "audio"))]
    #[test]
    fn every_format_with_a_play_button_is_decoded() {
        for (name, tone) in TONES {
            assert!(is_audio_filename(name));
            let sound = imp::decode(tone.to_vec()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let loudest = sound.map(|s| s.unsigned_abs()).max();
            assert!(loudest > Some(1000), "{name} is silent: {loudest:?}");
        }
    }

    /// A damaged file ends early or is refused. A panic while opening it
    /// would take the app down, and one while playing it runs on the sound
    /// thread, after which nothing plays until a restart.
    #[cfg(any(target_os = "windows", target_os = "macos", feature = "audio"))]
    #[test]
    fn a_damaged_file_does_not_panic() {
        use rodio::Source;
        let play = |bytes: Vec<u8>| {
            if let Ok(sound) = imp::decode(bytes) {
                assert!(sound.sample_rate() > 0 && sound.channels() > 0);
                sound.take(100_000).count();
            }
        };
        for (name, tone) in TONES {
            // Every byte of the FLAC files, whose decoder is the one known
            // to panic, and a sample of the rest to keep this quick.
            let step = if name.ends_with(".flac") { 1 } else { 13 };
            for cut in (0..tone.len()).step_by(step) {
                play(tone[..cut].to_vec());
            }
            for at in (0..tone.len()).step_by(step) {
                for value in [0x00, 0x7F, 0xFF] {
                    let mut bad = tone.to_vec();
                    bad[at] = value;
                    play(bad);
                }
            }
        }
    }

    /// A build with playback can only fail to start for want of a device.
    #[cfg(any(target_os = "windows", target_os = "macos", feature = "audio"))]
    #[test]
    fn a_build_with_playback_names_the_output_device() {
        assert!(UNAVAILABLE.contains("no output device"), "{UNAVAILABLE}");
    }
}
