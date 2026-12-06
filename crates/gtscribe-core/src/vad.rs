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

/// What the voice did around a pause, besides how long it was: whether it
/// sounds like the end of a sentence (positive) or like a comma (negative),
/// in logits. Speakers end a sentence more quietly than they speak, and
/// begin the next one higher than they stopped; inside a sentence they
/// do so less. Ready a third of a second after the speech came back.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    /// When the pause ended, as in [`Pause`] (`start + length`).
    pub end: Duration,
    pub value: f32,
}

/// Pauses shorter than this get no cue (15 frames: 0.3 s).
const CUE_MIN_FRAMES: u64 = 15;
/// Speech looked at on either side of a pause for its pitch (0.36 s).
const PITCH_SAMPLES: usize = 5760;
/// Frames before a pause whose loudest is how loud the speaker stopped.
const LAST_FRAMES: usize = 12;
/// The cue's weights, fitted on 299 long LibriSpeech recordings recognized
/// live (docs/text-quality.md): logits per dB the speech before the pause
/// is louder than the speaker's median, and per semitone the speech after
/// it starts higher than the speech before it ended, around the averages.
const CUE_PER_DB: f32 = -0.090;
const CUE_DB_AVERAGE: f32 = 2.35;
const CUE_PER_SEMITONE: f32 = 0.080;
const CUE_SEMITONES_AVERAGE: f32 = 3.67;
const CUE_SCALE: f32 = 2.0;

/// A pause long enough for a cue, waiting for the speech after it.
#[derive(Debug, Clone)]
struct CueJob {
    end: Duration,
    louder_by: f32,
    voiced_from: f32,
    before: Vec<i16>,
    after: Vec<i16>,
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
    /// The last samples fed, for the pitch before a pause.
    recent: Vec<i16>,
    /// The level in dB of the last frames.
    recent_db: std::collections::VecDeque<f32>,
    /// How many speech frames were at each whole dB: their median is how
    /// loud this speaker speaks.
    speech_db: [u32; 100],
    /// Taken when the quiet began: how much louder than the speaker's
    /// median the speech ended, the voicing threshold, the speech before.
    at_quiet: Option<(f32, f32, Vec<i16>)>,
    jobs: Vec<CueJob>,
    cues: Vec<Cue>,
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
            recent: Vec::with_capacity(PITCH_SAMPLES + FRAME_BYTES),
            recent_db: std::collections::VecDeque::with_capacity(LAST_FRAMES + 1),
            speech_db: [0; 100],
            at_quiet: None,
            jobs: Vec::new(),
            cues: Vec::new(),
        }
    }

    /// Feed PCM of any length; returns the pauses that ended in it (speech
    /// came back), oldest first. Their cues come later, from
    /// [`Self::take_cues`].
    pub fn push(&mut self, pcm: &[u8]) -> Vec<Pause> {
        let mut out = Vec::new();
        let mut pending = std::mem::take(&mut self.pending);
        frames(&mut pending, pcm, |f| self.frame(f, &mut out));
        self.pending = pending;
        out
    }

    /// The cues worked out so far, oldest first; each once.
    pub fn take_cues(&mut self) -> Vec<Cue> {
        std::mem::take(&mut self.cues)
    }

    fn frame(&mut self, f: &[u8], out: &mut Vec<Pause>) {
        let rms = frame_rms(f);
        let db = 20.0 * rms.max(1.0).log10();
        let samples: Vec<i16> = f
            .chunks_exact(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]]))
            .collect();
        if self.meter.loud(rms) {
            if self.quiet_from.is_some() || self.frames == 0 {
                self.heard_before_run = self.heard_speech;
            }
            if let (true, Some(from)) = (self.heard_speech, self.quiet_from.take()) {
                out.push(Pause {
                    start: frame_time(from),
                    length: frame_time(self.frames - from),
                });
                if let (Some((louder_by, voiced_from, before)), true) =
                    (self.at_quiet.take(), self.frames - from >= CUE_MIN_FRAMES)
                {
                    self.jobs.push(CueJob {
                        end: frame_time(self.frames),
                        louder_by,
                        voiced_from,
                        before,
                        after: Vec::with_capacity(PITCH_SAMPLES),
                    });
                }
            }
            // (A run that turns out to be the room growing louder was
            // not speech.)
            self.heard_speech = !self.meter.rose || self.heard_before_run;
            self.speech_db[(db as usize).min(99)] += 1;
        } else if self.quiet_from.is_none() {
            self.quiet_from = Some(self.frames);
            let level = median_db(&self.speech_db);
            let peak = self.recent_db.iter().cloned().fold(f32::MIN, f32::max);
            self.at_quiet = (peak > f32::MIN).then(|| {
                (
                    peak - level,
                    10f32.powf((level - 18.0) / 20.0).max(ABSOLUTE_FLOOR),
                    self.recent.clone(),
                )
            });
        }
        // The speech after each waiting pause.
        for job in &mut self.jobs {
            let room = PITCH_SAMPLES - job.after.len();
            job.after
                .extend_from_slice(&samples[..room.min(samples.len())]);
        }
        let (done, waiting): (Vec<CueJob>, Vec<CueJob>) = std::mem::take(&mut self.jobs)
            .into_iter()
            .partition(|j| j.after.len() == PITCH_SAMPLES);
        self.jobs = waiting;
        for job in done {
            let mut value = CUE_PER_DB * (job.louder_by - CUE_DB_AVERAGE);
            if let (Some(before), Some(after)) = (
                pitch(&job.before, job.voiced_from),
                pitch(&job.after, job.voiced_from),
            ) {
                let semitones = 12.0 * (after / before).log2();
                value += CUE_PER_SEMITONE * (semitones - CUE_SEMITONES_AVERAGE);
            }
            self.cues.push(Cue {
                end: job.end,
                value: CUE_SCALE * value,
            });
        }
        self.recent.extend_from_slice(&samples);
        if self.recent.len() > PITCH_SAMPLES {
            self.recent.drain(..self.recent.len() - PITCH_SAMPLES);
        }
        self.recent_db.push_back(db);
        if self.recent_db.len() > LAST_FRAMES {
            self.recent_db.pop_front();
        }
        self.frames += 1;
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

/// The median of whole-dB counts (0 when there are none).
fn median_db(counts: &[u32; 100]) -> f32 {
    let total: u32 = counts.iter().sum();
    let mut seen = 0;
    for (db, &n) in counts.iter().enumerate() {
        seen += n;
        if total > 0 && 2 * seen >= total {
            return db as f32;
        }
    }
    0.0
}

/// The pitch in Hz of 16 kHz speech: the median over 40 ms windows every
/// 20 ms of the voiced ones (louder than `voiced_from`, and repeating
/// themselves between 70 and 400 Hz), when at least three are.
fn pitch(samples: &[i16], voiced_from: f32) -> Option<f32> {
    let mut found = Vec::new();
    let mut at = 0;
    let mut x = [0f32; 640];
    while at + 640 <= samples.len() {
        let window = &samples[at..at + 640];
        let mean = window.iter().map(|&v| f32::from(v)).sum::<f32>() / 640.0;
        for (o, &v) in x.iter_mut().zip(window) {
            *o = f32::from(v) - mean;
        }
        let energy: f32 = x.iter().map(|v| v * v).sum();
        if (energy / 640.0).sqrt() >= voiced_from {
            let (mut best, mut best_lag) = (f32::MIN, 0);
            for lag in 40..229 {
                let c: f32 = x[..640 - lag]
                    .iter()
                    .zip(&x[lag..])
                    .map(|(a, b)| a * b)
                    .sum();
                if c > best {
                    (best, best_lag) = (c, lag);
                }
            }
            if best > 0.4 * energy {
                found.push(16_000.0 / best_lag as f32);
            }
        }
        at += 320;
    }
    if found.len() < 3 {
        return None;
    }
    found.sort_by(f32::total_cmp);
    let n = found.len();
    Some(if n % 2 == 1 {
        found[n / 2]
    } else {
        (found[n / 2 - 1] + found[n / 2]) / 2.0
    })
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

    #[test]
    fn cues_come_for_the_long_pauses_after_the_speech_after_them() {
        // The test recording: four pauses of 0.3 s or more. Values as the
        // measurement script gives them (docs/text-quality.md).
        let audio = speech();
        let expected = [
            (3.28, 0.042),
            (4.02, -0.530),
            (5.42, -1.323),
            (8.20, -1.016),
        ];
        for piece in [3200, 1000, 641] {
            let mut d = PauseDetector::new();
            let mut cues = Vec::new();
            for (k, chunk) in audio.chunks(piece).enumerate() {
                d.push(chunk);
                cues.extend(d.take_cues());
                // A cue comes no sooner than 0.36 s after its pause ended.
                let fed = ((k + 1) * piece).min(audio.len()) as f32 / 32_000.0;
                for c in &cues {
                    assert!(fed >= c.end.as_secs_f32() + 0.35, "{c:?} at {fed}");
                }
            }
            assert_eq!(cues.len(), expected.len(), "{cues:?}");
            for (c, (end, value)) in cues.iter().zip(expected) {
                assert!((c.end.as_secs_f32() - end).abs() < 0.001, "{c:?}");
                assert!((c.value - value).abs() < 0.01, "{c:?}");
            }
            assert!(d.take_cues().is_empty());
        }
        // Pauses shorter than 0.3 s get none; silence and noise give none.
        let mut d = PauseDetector::new();
        d.push(&noise(32_000 * 5, 60));
        assert!(d.take_cues().is_empty());
    }
}
