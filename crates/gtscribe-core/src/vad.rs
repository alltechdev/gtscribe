//! End-of-speech detection from audio level alone.
//!
//! Dictation usually ends when the speaker stops, not when they press a
//! button. Feed the same PCM that goes to the session; once speech has been
//! heard and then a stretch of quiet follows, [`SilenceDetector::push`]
//! returns `true` and the application can call `finish()`. It is a level
//! meter with an adaptive noise floor, cheap enough for any device.

use std::time::Duration;

const FRAME_BYTES: usize = 640; // 20 ms at 16 kHz, 16-bit mono
/// Never treat anything quieter than this as speech (about -46 dBFS).
const ABSOLUTE_FLOOR: f32 = 160.0;

pub struct SilenceDetector {
    hold_frames: u32,
    min_speech_frames: u32,
    pending: Vec<u8>,
    noise: f32,
    speech_run: u32,
    quiet_run: u32,
    heard_speech: bool,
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
            noise: ABSOLUTE_FLOOR,
            speech_run: 0,
            quiet_run: 0,
            heard_speech: false,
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
        let mut sum = 0f64;
        for s in frame.chunks_exact(2) {
            let v = f64::from(i16::from_le_bytes([s[0], s[1]]));
            sum += v * v;
        }
        let rms = (sum / (frame.len() / 2) as f64).sqrt() as f32;
        let threshold = (self.noise * 3.0).max(ABSOLUTE_FLOOR);
        if rms > threshold {
            self.speech_run += 1;
            self.quiet_run = 0;
            if self.speech_run >= self.min_speech_frames {
                self.heard_speech = true;
            }
        } else {
            self.speech_run = 0;
            self.quiet_run += 1;
            // Follow the background level slowly, and only while it is quiet.
            self.noise += (rms.max(1.0) - self.noise) * 0.05;
            if self.heard_speech && self.quiet_run >= self.hold_frames {
                self.ended = true;
            }
        }
    }

    /// Feed PCM of any length. Returns `true` from the moment speech has
    /// been followed by the configured quiet, and keeps returning `true`.
    pub fn push(&mut self, pcm: &[u8]) -> bool {
        self.pending.extend_from_slice(pcm);
        let whole = self.pending.len() / FRAME_BYTES * FRAME_BYTES;
        let frames: Vec<u8> = self.pending.drain(..whole).collect();
        for f in frames.chunks_exact(FRAME_BYTES) {
            self.frame(f);
        }
        self.ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech() -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/public-jfk.pcm")).unwrap()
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
        for audio in [vec![0u8; 32_000 * 10], noise(32_000 * 10, 60), noise(32_000 * 10, 2000)] {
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
}
