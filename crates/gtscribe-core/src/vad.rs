//! End-of-speech and pause detection from audio level alone.
//!
//! Dictation usually ends when the speaker stops, not when they press a
//! button. Feed the same PCM that goes to the session; once speech has been
//! heard and then a stretch of quiet follows, [`SilenceDetector::push`]
//! returns `true` and the application can call `finish()`. It is a level
//! meter with an adaptive noise floor, cheap enough for any device.
//!
//! [`PauseDetector`] uses the same meter to report the pauses inside
//! speech, which help to place punctuation.

use std::time::Duration;

const FRAME_BYTES: usize = 640; // 20 ms at 16 kHz, 16-bit mono
/// Never treat anything quieter than this as speech (about -46 dBFS).
const ABSOLUTE_FLOOR: f32 = 160.0;

/// Root mean square of one frame of 16-bit little-endian samples.
fn frame_rms(frame: &[u8]) -> f32 {
    let mut sum = 0f64;
    for s in frame.chunks_exact(2) {
        let v = f64::from(i16::from_le_bytes([s[0], s[1]]));
        sum += v * v;
    }
    (sum / (frame.len() / 2).max(1) as f64).sqrt() as f32
}

/// Speech or not, frame by frame, over a background level that it follows
/// slowly while it is quiet.
#[derive(Debug, Clone)]
struct Meter {
    noise: f32,
    /// Frames in a row that were loud, and the quietest of them.
    loud_run: u32,
    loud_least: f32,
    /// The background level when the sound went away altogether.
    before_nothing: Option<f32>,
    nothing_run: u32,
    /// Quiet frames with sound in them that the level has followed: before
    /// there were some, the level is where it starts, not the room's.
    measured: u32,
    /// The last frame showed the background to have risen: what was
    /// taken for sound since it last was quiet was the room.
    rose: bool,
}

const MEASURED_AFTER: u32 = 10;

/// A frame below this is no sound at all: a muted microphone, a gap in
/// the capture, silence put into a file. It says nothing about the room.
const NOTHING: f32 = 4.0;

/// After this many loud frames in a row (three seconds: speech dips below
/// its level between words far more often) the background is taken to
/// have risen to the quietest of them.
const RISEN_AFTER: u32 = 150;

impl Meter {
    fn new() -> Self {
        Meter {
            noise: ABSOLUTE_FLOOR,
            loud_run: 0,
            loud_least: f32::MAX,
            before_nothing: None,
            nothing_run: 0,
            measured: 0,
            rose: false,
        }
    }

    fn loud(&mut self, rms: f32) -> bool {
        // Through digital silence the level falls to nothing, as it
        // should; when the sound comes back, so does the room, at the
        // level it had. (Without this, every frame of the room counted as
        // speech from then on, for good, since the level only moves on
        // frames that are not speech: no pause was found any more and the
        // end of speech never came.)
        if rms < NOTHING {
            if self.measured >= MEASURED_AFTER {
                self.before_nothing.get_or_insert(self.noise);
            }
            self.nothing_run += 1;
        } else {
            // (Half a second of it at least: a clean recording dips below
            // the mark between words without the sound having gone.)
            if let (Some(room), true) = (self.before_nothing.take(), self.nothing_run >= 25) {
                self.noise = self.noise.max(room);
            }
            self.nothing_run = 0;
        }
        let loud = rms > (self.noise * 3.0).max(ABSOLUTE_FLOOR);
        self.rose = false;
        if !loud {
            self.noise += (rms.max(1.0) - self.noise) * 0.05;
            if rms >= NOTHING {
                self.measured = self.measured.saturating_add(1);
            }
            (self.loud_run, self.loud_least) = (0, f32::MAX);
        } else {
            // The same trap from the other side: the room grows louder
            // than three times what it was (a fan comes on, a window is
            // opened). Nothing counts as quiet any more, so the level
            // cannot follow. Three seconds without one quiet frame is not
            // speech: the quietest of them is the background now.
            self.loud_run += 1;
            self.loud_least = self.loud_least.min(rms);
            if self.loud_run >= RISEN_AFTER {
                self.noise = self.noise.max(self.loud_least / 3.0 * 1.1);
                (self.loud_run, self.loud_least) = (0, f32::MAX);
                self.rose = true;
            }
        }
        loud
    }
}

/// Split PCM of any length into whole frames, keeping the rest for later.
fn frames(pending: &mut Vec<u8>, pcm: &[u8], mut each: impl FnMut(&[u8])) {
    pending.extend_from_slice(pcm);
    let whole = pending.len() / FRAME_BYTES * FRAME_BYTES;
    for f in pending[..whole].chunks_exact(FRAME_BYTES) {
        each(f);
    }
    pending.drain(..whole);
}

pub struct SilenceDetector {
    hold_frames: u32,
    min_speech_frames: u32,
    pending: Vec<u8>,
    meter: Meter,
    speech_run: u32,
    quiet_run: u32,
    heard_speech: bool,
    /// Whether speech had been heard before the present run of sound.
    heard_before_run: bool,
    ended: bool,
}

impl SilenceDetector {
    /// `hold` is how long the quiet must last after speech (the original
    /// keyboard used two seconds).
    pub fn new(hold: Duration) -> Self {
        SilenceDetector {
            hold_frames: (hold.as_millis() as u32 / 20).max(1),
            min_speech_frames: 8, // 160 ms of sound before it counts as speech
            pending: Vec::new(),
            meter: Meter::new(),
            speech_run: 0,
            quiet_run: 0,
            heard_speech: false,
            heard_before_run: false,
            ended: false,
        }
    }

    /// True once speech has been detected at least once.
    pub fn heard_speech(&self) -> bool {
        self.heard_speech
    }

    /// Forget everything and start over.
    pub fn reset(&mut self) {
        let hold = self.hold_frames;
        *self = SilenceDetector::new(Duration::from_millis(u64::from(hold) * 20));
    }

    fn frame(&mut self, frame: &[u8]) {
        if self.meter.loud(frame_rms(frame)) {
            if self.speech_run == 0 {
                self.heard_before_run = self.heard_speech;
            }
            self.speech_run += 1;
            self.quiet_run = 0;
            if self.speech_run >= self.min_speech_frames {
                self.heard_speech = true;
            }
            if self.meter.rose {
                // It was the room growing louder, not speech.
                self.heard_speech = self.heard_before_run;
                self.speech_run = 0;
            }
        } else {
            self.speech_run = 0;
            self.quiet_run += 1;
            if self.heard_speech && self.quiet_run >= self.hold_frames {
                self.ended = true;
            }
        }
    }

    /// Feed PCM of any length. Returns `true` from the moment speech has
    /// been followed by the configured quiet, and keeps returning `true`.
    pub fn push(&mut self, pcm: &[u8]) -> bool {
        let mut pending = std::mem::take(&mut self.pending);
        frames(&mut pending, pcm, |f| self.frame(f));
        self.pending = pending;
        self.ended
    }
}

/// A pause inside speech, in audio time (from the first PCM fed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pause {
    pub start: Duration,
    pub length: Duration,
}

/// Reports each pause between stretches of speech when the speaker goes on
/// after it: that moment, the words recognized so far are the words before
/// the pause, which is where a sentence end or a comma is now more likely.
/// Feed it the PCM that goes to the session.
#[derive(Debug, Clone)]
pub struct PauseDetector {
    pending: Vec<u8>,
    meter: Meter,
    frames: u64,
    quiet_from: Option<u64>,
    heard_speech: bool,
    heard_before_run: bool,
}

impl Default for PauseDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl PauseDetector {
    pub fn new() -> Self {
        PauseDetector {
            pending: Vec::new(),
            meter: Meter::new(),
            frames: 0,
            quiet_from: None,
            heard_speech: false,
            heard_before_run: false,
        }
    }

    /// Feed PCM of any length; returns the pauses that ended in it (speech
    /// came back), oldest first.
    pub fn push(&mut self, pcm: &[u8]) -> Vec<Pause> {
        let mut out = Vec::new();
        let mut pending = std::mem::take(&mut self.pending);
        frames(&mut pending, pcm, |f| {
            if self.meter.loud(frame_rms(f)) {
                if self.quiet_from.is_some() || self.frames == 0 {
                    self.heard_before_run = self.heard_speech;
                }
                if let (true, Some(from)) = (self.heard_speech, self.quiet_from.take()) {
                    out.push(Pause {
                        start: frame_time(from),
                        length: frame_time(self.frames - from),
                    });
                }
                // (A run that turns out to be the room growing louder was
                // not speech.)
                self.heard_speech = !self.meter.rose || self.heard_before_run;
            } else if self.quiet_from.is_none() {
                self.quiet_from = Some(self.frames);
            }
            self.frames += 1;
        });
        self.pending = pending;
        out
    }

    /// True while the audio last fed is speech (or anything as loud).
    pub fn speaking(&self) -> bool {
        self.heard_speech && self.quiet_from.is_none()
    }

    /// How long it has been quiet since the last speech, if speech was heard.
    pub fn quiet_for(&self) -> Option<Duration> {
        match (self.heard_speech, self.quiet_from) {
            (true, Some(from)) => Some(frame_time(self.frames - from)),
            _ => None,
        }
    }
}

fn frame_time(frames: u64) -> Duration {
    Duration::from_millis(frames * 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/public-jfk.pcm"
        ))
        .unwrap()
    }

    fn noise(bytes: usize, amplitude: i16) -> Vec<u8> {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut out = Vec::with_capacity(bytes);
        while out.len() < bytes {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let v = ((seed % (2 * amplitude as u64 + 1)) as i64 - i64::from(amplitude)) as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Seconds of audio fed before the detector fired, in 50 ms writes.
    fn fired_after(d: &mut SilenceDetector, audio: &[u8]) -> Option<f32> {
        for (i, chunk) in audio.chunks(1600).enumerate() {
            if d.push(chunk) {
                return Some((i + 1) as f32 * 0.05);
            }
        }
        None
    }

    #[test]
    fn fires_two_seconds_after_real_speech_ends() {
        let mut audio = speech();
        audio.extend(vec![0u8; 32_000 * 4]);
        let mut d = SilenceDetector::new(Duration::from_secs(2));
        let t = fired_after(&mut d, &audio).expect("should fire");
        assert!(d.heard_speech());
        // The recording is 11 s; its speech ends a little before that.
        assert!((12.0..=13.3).contains(&t), "fired at {t} s");
    }

    #[test]
    fn does_not_fire_during_the_recording_or_on_pauses_inside_it() {
        let mut d = SilenceDetector::new(Duration::from_secs(2));
        assert_eq!(fired_after(&mut d, &speech()), None);
        assert!(d.heard_speech());
    }

    #[test]
    fn silence_or_steady_noise_alone_never_fires() {
        for audio in [
            vec![0u8; 32_000 * 10],
            noise(32_000 * 10, 60),
            noise(32_000 * 10, 2000),
        ] {
            let mut d = SilenceDetector::new(Duration::from_secs(1));
            let fired = fired_after(&mut d, &audio);
            // Steady loud noise may register as sound, but it never goes quiet.
            assert_eq!(fired, None);
        }
    }

    #[test]
    fn fires_over_background_noise_too() {
        let mut audio = noise(32_000 * 2, 150);
        let s = speech();
        let hiss = noise(s.len() + 32_000 * 4, 150);
        // Mix speech into the hiss, then leave four seconds of hiss alone.
        let mut mixed = hiss.clone();
        for (i, pair) in s.chunks_exact(2).enumerate() {
            let a = i16::from_le_bytes([pair[0], pair[1]]);
            let b = i16::from_le_bytes([hiss[2 * i], hiss[2 * i + 1]]);
            mixed[2 * i..2 * i + 2].copy_from_slice(&a.saturating_add(b).to_le_bytes());
        }
        audio.extend(mixed);
        let mut d = SilenceDetector::new(Duration::from_secs(2));
        let t = fired_after(&mut d, &audio).expect("should fire over hiss");
        assert!((14.0..=15.5).contains(&t), "fired at {t} s");
    }

    #[test]
    fn speaking_follows_the_audio() {
        let mut d = PauseDetector::new();
        assert!(!d.speaking());
        d.push(&vec![0u8; 16_000]);
        assert!(!d.speaking(), "silence before any speech");
        // The recording is speech for most of its length: counted in 50 ms
        // pieces, between half and all of it.
        let audio = speech();
        let mut spoken = 0;
        for piece in audio.chunks(1600) {
            d.push(piece);
            spoken += usize::from(d.speaking());
        }
        let pieces = audio.len() / 1600;
        assert!(
            spoken > pieces / 2 && spoken < pieces,
            "{spoken} of {pieces}"
        );
        d.push(&vec![0u8; 16_000]);
        assert!(!d.speaking(), "silence after speech");
    }

    fn pauses_of(audio: &[u8], chunk: usize) -> Vec<Pause> {
        let mut d = PauseDetector::new();
        audio.chunks(chunk).flat_map(|c| d.push(c)).collect()
    }

    #[test]
    fn finds_the_pauses_between_phrases_of_real_speech() {
        // "And so, my fellow Americans: ask not what your country can do for
        // you, ask what you can do for your country." The speaker stops for
        // about a second after "Americans" and after "not", and for about
        // half a second after "for you".
        let p = pauses_of(&speech(), 1600);
        let long: Vec<f32> = p
            .iter()
            .filter(|p| p.length >= Duration::from_millis(400))
            .map(|p| p.start.as_secs_f32())
            .collect();
        assert_eq!(long.len(), 3, "{p:?}");
        let lengths: Vec<u128> = p
            .iter()
            .filter(|p| p.length >= Duration::from_millis(400))
            .map(|p| p.length.as_millis())
            .collect();
        assert!(
            lengths[0] >= 900 && lengths[1] >= 900 && (400..900).contains(&lengths[2]),
            "{lengths:?}"
        );
        assert!(
            long[0] < long[1] && long[1] < long[2] && long[2] < 9.0,
            "{long:?}"
        );
        // The same pauses whatever the size of the writes.
        assert_eq!(pauses_of(&speech(), 777), p);
        assert_eq!(pauses_of(&speech(), 32_000), p);
    }

    #[test]
    fn no_pauses_without_speech_and_none_before_it() {
        assert!(pauses_of(&vec![0u8; 32_000 * 5], 1600).is_empty());
        assert!(pauses_of(&noise(32_000 * 5, 60), 1600).is_empty());
        let mut audio = vec![0u8; 32_000 * 2];
        audio.extend(speech());
        let p = pauses_of(&audio, 1600);
        assert!(p.iter().all(|p| p.start > Duration::from_secs(2)), "{p:?}");
        // A pause still going on is not reported, but can be read.
        let mut d = PauseDetector::new();
        assert_eq!(d.quiet_for(), None);
        d.push(&speech());
        d.push(&vec![0u8; 32_000]);
        assert!(d.quiet_for().unwrap() >= Duration::from_secs(1));
    }

    #[test]
    fn odd_sized_writes_and_reset() {
        let mut audio = speech();
        audio.extend(vec![0u8; 32_000 * 3]);
        let mut d = SilenceDetector::new(Duration::from_secs(2));
        let mut fired = false;
        for chunk in audio.chunks(777) {
            fired |= d.push(chunk);
        }
        assert!(fired);
        assert!(d.push(&[]), "stays fired");
        d.reset();
        assert!(!d.heard_speech());
        assert!(!d.push(&vec![0u8; 64_000]));
    }

    /// Pauses of at least half a second found in `audio` from `from` seconds on.
    fn long_pauses(audio: &[u8], from: f32) -> usize {
        PauseDetector::new()
            .push(audio)
            .iter()
            .filter(|p| p.start.as_secs_f32() >= from && p.length.as_secs_f32() >= 0.5)
            .count()
    }

    #[test]
    fn pauses_are_found_again_after_digital_silence() {
        // Seen live: two readings with silence between them in one
        // session; the second got no punctuation. Through the zeros the
        // background level fell to nothing, and afterwards the room
        // itself counted as speech for good.
        let alone = long_pauses(&speech(), 0.0);
        assert!(alone >= 3, "{alone}");
        let mut audio = speech();
        audio.extend(vec![0u8; 32_000 * 25]);
        audio.extend(speech());
        assert_eq!(long_pauses(&audio, 36.0), alone);
        // And the end of speech still comes after the second reading.
        audio.extend(vec![0u8; 32_000 * 4]);
        let mut d = SilenceDetector::new(Duration::from_secs(2));
        assert!(fired_after(&mut d, &audio).is_some());
    }

    #[test]
    fn pauses_are_found_again_after_the_room_grows_louder() {
        // The same recording with a hiss under it four times as loud as
        // the level the meter starts from: a fan comes on. Within three
        // seconds the level has followed.
        let mut audio = speech();
        let quiet_part = audio.len();
        audio.extend(speech());
        let hiss = noise(audio.len() - quiet_part, 1100);
        for (k, pair) in audio[quiet_part..].chunks_exact_mut(2).enumerate() {
            let v = i16::from_le_bytes([pair[0], pair[1]])
                .saturating_add(i16::from_le_bytes([hiss[2 * k], hiss[2 * k + 1]]));
            pair.copy_from_slice(&v.to_le_bytes());
        }
        let found = long_pauses(&audio, 11.0 + 3.0);
        assert!(found >= 2, "{found}");
        // And the end of speech comes although the hiss goes on.
        audio.extend(noise(32_000 * 4, 1100));
        let mut d = SilenceDetector::new(Duration::from_secs(2));
        assert!(fired_after(&mut d, &audio).is_some());
    }
}
