//! A steady speech level for the service.
//!
//! The service follows the loudest speech of a session: when the level
//! then falls by much more than 10 dB (the speaker turns away or leans
//! back, a second and quieter person speaks), it leaves many of the
//! quieter words out, as if they were someone in the background.
//! [`Leveler`] raises speech that has fallen more than 6 dB below the
//! loudest so far to 6 dB below it. Audio at a steady level passes through
//! unchanged, sample for sample; nothing is ever turned down, and the
//! level is not raised while nobody speaks. It works on the samples as
//! they come, with no delay.

const FRAME: u32 = 320; // 20 ms at 16 kHz
/// Never treat anything quieter than this as speech (about -66 dBFS:
/// recordings made at a very low level are still levelled).
const FLOOR: f32 = 16.0;
/// Speech may fall this far below the loudest so far (6 dB).
const ALLOWED: f32 = 0.5;
/// The loudest frame of the last this many frames of speech is the level
/// of the speech now (0.8 s).
const WINDOW: usize = 40;
const LONGEST_WINDOW: usize = 250;
const MAX_GAIN: f32 = 31.6; // +30 dB
/// Raised speech stays below this (about -12 dBFS), away from clipping.
const CEILING: f32 = 8000.0;

/// Keeps quieter speech near the level of the loudest; see the module
/// text.
#[derive(Debug, Clone)]
pub struct Leveler {
    /// Half of a sample, when a piece of audio ended in the middle of one.
    carry: Option<u8>,
    noise: f32,
    energy: f64,
    count: u32,
    /// Levels of the latest frames of speech.
    recent: [f32; LONGEST_WINDOW],
    window: usize,
    allowed: f32,
    next: usize,
    filled: usize,
    /// The loudest level speech has had in this session.
    loudest: f32,
    gain: f32,
    wanted: f32,
}

impl Default for Leveler {
    fn default() -> Self {
        Self::new()
    }
}

impl Leveler {
    pub fn new() -> Self {
        Self::with(ALLOWED, WINDOW)
    }

    /// For measurements: speech may fall to `allowed` times the loudest
    /// level so far (0.5: 6 dB below) before it is raised to there, and
    /// its level now is the loudest of the last `window` frames of speech
    /// (20 ms each, at most 250).
    pub fn with(allowed: f32, window: usize) -> Self {
        Leveler {
            carry: None,
            noise: FLOOR,
            energy: 0.0,
            count: 0,
            recent: [0.0; LONGEST_WINDOW],
            window: window.clamp(1, LONGEST_WINDOW),
            allowed: allowed.clamp(0.01, 1.0),
            next: 0,
            filled: 0,
            loudest: 0.0,
            gain: 1.0,
            wanted: 1.0,
        }
    }

    /// Half a sample still waiting for its other half, taken out: what
    /// the audio ended with if it ended in the middle of a sample.
    pub fn rest(&mut self) -> Option<u8> {
        self.carry.take()
    }

    /// The gain in use now (1.0: unchanged).
    pub fn gain(&self) -> f32 {
        self.gain
    }

    fn frame_done(&mut self) {
        let rms = (self.energy / f64::from(self.count.max(1))).sqrt() as f32;
        self.energy = 0.0;
        self.count = 0;
        let speech = rms > (self.noise * 3.0).max(FLOOR);
        if !speech {
            self.noise += (rms.max(1.0) - self.noise) * 0.05;
            return;
        }
        self.recent[self.next] = rms;
        self.next = (self.next + 1) % self.window;
        self.filled = (self.filled + 1).min(self.window);
        let now = self.recent[..self.filled]
            .iter()
            .fold(0.0f32, |a, &b| a.max(b));
        self.loudest = self.loudest.max(now);
        let aim = (self.loudest * self.allowed).min(CEILING);
        self.wanted = (aim / now).clamp(1.0, MAX_GAIN);
    }

    /// Level 16-bit little-endian mono PCM of any length. Returns as many
    /// bytes as it was given, apart from half a sample at the end of a
    /// piece, which comes with the next one.
    pub fn process(&mut self, pcm: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(pcm.len() + 1);
        let mut bytes = pcm.iter().copied();
        loop {
            let low = match self.carry.take() {
                Some(b) => b,
                None => match bytes.next() {
                    Some(b) => b,
                    None => break,
                },
            };
            let Some(high) = bytes.next() else {
                self.carry = Some(low);
                break;
            };
            let sample = f32::from(i16::from_le_bytes([low, high]));
            self.energy += f64::from(sample) * f64::from(sample);
            self.count += 1;
            // A sample that would clip: the speaker is back at the
            // microphone before a frame has said so.
            if self.gain > 1.0 && sample.abs() * self.gain > 30000.0 {
                self.gain = (30000.0 / sample.abs()).max(1.0);
                self.wanted = self.wanted.min(self.gain);
            }
            // Down within milliseconds, up over a tenth of a second.
            if self.wanted < self.gain {
                self.gain += (self.wanted - self.gain) * 0.01;
                if self.gain < 1.001 {
                    self.gain = 1.0;
                }
            } else if self.wanted > self.gain {
                self.gain += (self.wanted - self.gain) * 0.0006;
            }
            if self.gain == 1.0 {
                out.extend_from_slice(&[low, high]);
            } else {
                let v = (sample * self.gain).clamp(-32768.0, 32767.0) as i16;
                out.extend_from_slice(&v.to_le_bytes());
            }
            if self.count == FRAME {
                self.frame_done();
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Leveler;

    fn tone(amplitude: f32, samples: usize) -> Vec<u8> {
        (0..samples)
            .flat_map(|i| {
                let v = (amplitude * (i as f32 * 0.2).sin()) as i16;
                v.to_le_bytes()
            })
            .collect()
    }

    fn rms(pcm: &[u8]) -> f32 {
        let n = pcm.len() / 2;
        let sum: f64 = pcm
            .chunks_exact(2)
            .map(|s| f64::from(i16::from_le_bytes([s[0], s[1]])).powi(2))
            .sum();
        (sum / n.max(1) as f64).sqrt() as f32
    }

    #[test]
    fn speech_that_falls_far_is_raised_to_six_decibels_below_the_loudest() {
        let mut leveler = Leveler::new();
        let loud = leveler.process(&tone(12000.0, 32000));
        let quiet = leveler.process(&tone(1200.0, 48000));
        // The loud part is untouched; after two seconds the part 20 dB
        // below it is 6 dB below it.
        assert_eq!(loud, tone(12000.0, 32000));
        let (a, b) = (rms(&loud), rms(&quiet[64000..]));
        assert!((a / b - 2.0).abs() < 0.2, "{a} {b}");
    }

    #[test]
    fn a_steady_level_passes_through_sample_for_sample() {
        let mut leveler = Leveler::new();
        // Speech that moves by 5 dB up and down, with pauses.
        let mut audio = Vec::new();
        for k in 0..20 {
            audio.extend(tone(if k % 2 == 0 { 6000.0 } else { 3400.0 }, 9000));
            audio.extend(tone(20.0, 4000));
        }
        assert_eq!(leveler.process(&audio), audio);
        assert_eq!(leveler.gain(), 1.0);
    }

    #[test]
    fn the_level_comes_back_down_when_the_speaker_does() {
        let mut leveler = Leveler::new();
        leveler.process(&tone(12000.0, 32000));
        leveler.process(&tone(600.0, 48000));
        assert!(leveler.gain() > 5.0);
        let back = leveler.process(&tone(12000.0, 32000));
        assert_eq!(leveler.gain(), 1.0);
        // Within a tenth of a second, and never clipped on the way.
        assert_eq!(back[6400..], tone(12000.0, 32000)[6400..]);
        assert!(back
            .chunks_exact(2)
            .all(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() < 32767));
    }

    #[test]
    fn silence_is_not_raised() {
        let mut leveler = Leveler::new();
        leveler.process(&tone(12000.0, 16000));
        leveler.process(&tone(1200.0, 32000));
        let gain = leveler.gain();
        assert!(gain > 2.0);
        let hiss = tone(40.0, 160000);
        let out = leveler.process(&hiss);
        assert!((leveler.gain() - gain).abs() < 0.01);
        assert!(rms(&out) < 40.0 * gain);
    }

    #[test]
    fn pieces_of_any_length_give_the_same_samples() {
        let audio = [tone(9000.0, 8000), tone(700.0, 24000)].concat();
        let whole = Leveler::new().process(&audio);
        let mut leveler = Leveler::new();
        let mut pieces = Vec::new();
        let mut at = 0;
        for size in [1usize, 3, 640, 7, 4001, 999, 100000].iter().cycle() {
            if at >= audio.len() {
                break;
            }
            let end = (at + size).min(audio.len());
            pieces.extend(leveler.process(&audio[at..end]));
            at = end;
        }
        assert_eq!(whole, pieces);
        assert_eq!(whole.len(), audio.len());
        assert_ne!(whole, audio);
    }

    #[test]
    fn raised_speech_stays_away_from_clipping() {
        let mut leveler = Leveler::new();
        leveler.process(&tone(30000.0, 32000));
        let out = leveler.process(&tone(2000.0, 64000));
        // 6 dB below the loudest would be 10,600 RMS; the ceiling is 8,000.
        assert!(rms(&out[96000..]) < 8200.0, "{}", rms(&out[96000..]));
    }
}
