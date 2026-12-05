//! Reading audio that is not yet in the form the service takes.
//!
//! [`Audio`] wraps any reader. If the data starts with a WAV header, the
//! samples are converted on the fly to signed 16-bit little-endian, 16 kHz,
//! mono; anything else passes through untouched, as raw PCM already in that
//! form, except files that announce themselves as another format (MP3
//! with a tag, Ogg, FLAC, MP4, WebM, AIFF), which are refused by name. Nothing is buffered beyond what the conversion needs, so it works
//! on files, pipes and sockets alike.
//!
//! WAV files may hold 8, 16, 24 or 32-bit integer samples, 32 or 64-bit
//! floating point, A-law or mu-law, with any number of channels (mixed down
//! by averaging) at 4 to 384 kHz.

use std::io::{self, Read};

/// The sample rate the service takes.
pub const RATE: u32 = 16_000;

/// Zero crossings of the resampling filter on each side of its centre.
const ZEROS: f64 = 12.0;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Encoding {
    Unsigned8,
    Int(u8),
    Float32,
    Float64,
    ALaw,
    MuLaw,
}

/// What a WAV header says about its samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: u16,
    encoding: Encoding,
}

impl Format {
    fn frame_bytes(&self) -> usize {
        usize::from(self.channels) * usize::from(self.bits / 8)
    }
}

/// If `bytes` begin like an MPEG audio layer III frame, its length.
fn mp3_frame_length(bytes: &[u8]) -> Option<usize> {
    let &[a, b, c, ..] = bytes else { return None };
    // Eleven sync bits, a valid version, layer III.
    if a != 0xFF || b & 0xE0 != 0xE0 || b & 0x18 == 0x08 || b & 0x06 != 0x02 {
        return None;
    }
    let version1 = b & 0x18 == 0x18;
    let bitrate = match (version1, c >> 4) {
        (_, 0 | 15) => return None,
        (true, i) => [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ][usize::from(i) - 1],
        (false, i) => {
            [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][usize::from(i) - 1]
        }
    };
    let rate = match (b & 0x18, (c >> 2) & 3) {
        (_, 3) => return None,
        (0x18, i) => [44_100, 48_000, 32_000][usize::from(i)],
        (0x10, i) => [22_050, 24_000, 16_000][usize::from(i)],
        (_, i) => [11_025, 12_000, 8_000][usize::from(i)],
    };
    let padding = usize::from((c >> 1) & 1);
    Some(if version1 { 144_000 } else { 72_000 } * bitrate / rate + padding)
}

fn alaw(byte: u8) -> f32 {
    let a = byte ^ 0x55;
    let mantissa = i32::from(a & 0x0f);
    let segment = i32::from((a & 0x70) >> 4);
    let magnitude = match segment {
        0 => (mantissa << 4) + 8,
        s => ((mantissa << 4) + 0x108) << (s - 1),
    };
    let value = if a & 0x80 != 0 { magnitude } else { -magnitude };
    value as f32 / 32768.0
}

fn mulaw(byte: u8) -> f32 {
    let u = !byte;
    let mantissa = i32::from(u & 0x0f);
    let segment = i32::from((u & 0x70) >> 4);
    let magnitude = (((mantissa << 3) + 0x84) << segment) - 0x84;
    let value = if u & 0x80 != 0 { -magnitude } else { magnitude };
    value as f32 / 32768.0
}

fn sample(bytes: &[u8], encoding: Encoding) -> f32 {
    match encoding {
        Encoding::Unsigned8 => (f32::from(bytes[0]) - 128.0) / 128.0,
        Encoding::Int(16) => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.0,
        Encoding::Int(24) => {
            (i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8) as f32 / 8_388_608.0
        }
        Encoding::Int(_) => {
            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32 / 2_147_483_648.0
        }
        Encoding::Float32 => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        Encoding::Float64 => f64::from_le_bytes(bytes[..8].try_into().expect("eight bytes")) as f32,
        Encoding::ALaw => alaw(bytes[0]),
        Encoding::MuLaw => mulaw(bytes[0]),
    }
}

/// Converts a stream of mono samples from one rate to 16 kHz with a
/// windowed-sinc filter, which also removes what 16 kHz cannot carry.
struct Resampler {
    /// Input samples per output sample, as a fraction in lowest terms: the
    /// position of output sample `n` is `n * up / down`, exactly.
    up: u64,
    down: u64,
    /// Filter cutoff as a fraction of the input sampling rate's half.
    cutoff: f64,
    /// Filter reach in input samples on each side.
    reach: usize,
    /// The filter for each position between two input samples, made when
    /// first needed. Usual rates have few (48 kHz: 1, 44.1 kHz: 160).
    kernels: Vec<Option<Box<[f32]>>>,
    /// Input samples not yet left behind; `window[0]` is sample `base`.
    window: Vec<f32>,
    base: i64,
    /// Total input samples received.
    received: i64,
    /// Next output sample number.
    next: u64,
}

/// Above this many filters they are computed each time instead of kept
/// (an unusual rate such as 44,056 Hz would need thousands).
const MAX_KERNELS: u64 = 2048;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

impl Resampler {
    fn new(rate: u32) -> Resampler {
        let g = gcd(u64::from(rate), u64::from(RATE));
        let (up, down) = (u64::from(rate) / g, u64::from(RATE) / g);
        let cutoff = (down as f64 / up as f64).min(1.0) * 0.94;
        let kernels = if down <= MAX_KERNELS {
            vec![None; down as usize]
        } else {
            Vec::new()
        };
        Resampler {
            up,
            down,
            cutoff,
            reach: (ZEROS / cutoff).ceil() as usize,
            kernels,
            window: Vec::new(),
            base: 0,
            received: 0,
            next: 0,
        }
    }

    /// The filter for a position `fraction` of the way from one input
    /// sample to the next: weights for the `2 * reach` samples around it,
    /// adding up to one.
    fn kernel(&self, fraction: f64) -> Box<[f32]> {
        let reach = self.reach as f64;
        let mut weights: Vec<f64> = (0..2 * self.reach)
            .map(|j| {
                // Distance from the position to tap j.
                let x = fraction - (j as f64 - (reach - 1.0));
                let t = x / reach;
                if t.abs() >= 1.0 {
                    return 0.0;
                }
                let phase = std::f64::consts::PI * self.cutoff * x;
                let sinc = if phase.abs() < 1e-9 {
                    1.0
                } else {
                    phase.sin() / phase
                };
                sinc * (0.5 + 0.5 * (std::f64::consts::PI * t).cos())
            })
            .collect();
        let sum: f64 = weights.iter().sum();
        if sum.abs() > 1e-9 {
            weights.iter_mut().for_each(|w| *w /= sum);
        }
        weights.into_iter().map(|w| w as f32).collect()
    }

    fn apply(&self, kernel: &[f32], centre: i64) -> f32 {
        let first = centre - self.reach as i64 + 1;
        let last = first + kernel.len() as i64;
        if first >= self.base && last <= self.received {
            // The usual case: every tap inside the window.
            let from = (first - self.base) as usize;
            kernel
                .iter()
                .zip(&self.window[from..from + kernel.len()])
                .map(|(w, x)| w * x)
                .sum()
        } else {
            // At the start and the end there is silence outside.
            kernel
                .iter()
                .enumerate()
                .map(|(j, w)| {
                    let index = first + j as i64;
                    if index < self.base || index >= self.received {
                        0.0
                    } else {
                        w * self.window[(index - self.base) as usize]
                    }
                })
                .sum()
        }
    }

    /// Add input; append every output sample that can now be computed.
    /// With `end`, also those that reach past the last input sample.
    fn push(&mut self, input: &[f32], end: bool, out: &mut Vec<f32>) {
        self.window.extend_from_slice(input);
        self.received += input.len() as i64;
        loop {
            let at = self.next * self.up;
            let (centre, phase) = ((at / self.down) as i64, at % self.down);
            if end {
                if centre >= self.received {
                    break;
                }
            } else if centre + self.reach as i64 >= self.received {
                break;
            }
            let value = if self.kernels.is_empty() {
                self.apply(&self.kernel(phase as f64 / self.down as f64), centre)
            } else {
                if self.kernels[phase as usize].is_none() {
                    self.kernels[phase as usize] =
                        Some(self.kernel(phase as f64 / self.down as f64));
                }
                self.apply(
                    self.kernels[phase as usize].as_deref().expect("just made"),
                    centre,
                )
            };
            out.push(value);
            self.next += 1;
        }
        // Forget input the filter can no longer reach.
        let keep_from = (self.next * self.up / self.down) as i64 - self.reach as i64;
        if keep_from > self.base {
            let drop = ((keep_from - self.base) as usize).min(self.window.len());
            self.window.drain(..drop);
            self.base += drop as i64;
        }
    }
}

enum Kind {
    /// Not yet known: the first bytes are still being collected.
    Unknown,
    /// Raw PCM in the service's form already.
    Raw,
    Wav {
        format: Format,
        left: Option<u64>,
        resampler: Option<Resampler>,
        carry: Vec<u8>,
    },
}

/// A reader that gives 16 kHz mono 16-bit PCM whatever it wraps: a WAV file
/// is converted, anything else is taken to be raw PCM and passed through.
pub struct Audio<R> {
    inner: R,
    kind: Kind,
    /// Converted bytes not yet handed out.
    ready: Vec<u8>,
    taken: usize,
    ended: bool,
    failed: Option<io::Error>,
    format: Option<Format>,
}

impl<R: Read> Audio<R> {
    pub fn new(inner: R) -> Audio<R> {
        Audio {
            inner,
            kind: Kind::Unknown,
            ready: Vec::new(),
            taken: 0,
            ended: false,
            failed: None,
            format: None,
        }
    }

    /// The format of the WAV file being converted; `None` for raw PCM, and
    /// before the first read.
    pub fn format(&self) -> Option<Format> {
        self.format
    }

    fn read_full(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut got = 0;
        while got < buf.len() {
            match self.inner.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(got)
    }

    fn skip(&mut self, mut bytes: u64) -> io::Result<()> {
        let mut sink = [0u8; 1024];
        while bytes > 0 {
            let want = bytes.min(sink.len() as u64) as usize;
            if self.read_full(&mut sink[..want])? < want {
                return Err(invalid("WAV file ends inside its header"));
            }
            bytes -= want as u64;
        }
        Ok(())
    }

    /// Read the first bytes and decide what this is.
    fn begin(&mut self) -> io::Result<()> {
        let mut head = [0u8; 12];
        let got = self.read_full(&mut head)?;
        if got < 12 || &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            // Files in other formats would be sent as noise: say so instead.
            let other = match &head[..got.min(4)] {
                [b'I', b'D', b'3', ..] => Some("an MP3 file"),
                b"OggS" => Some("an Ogg file"),
                b"fLaC" => Some("a FLAC file"),
                b"FORM" => Some("an AIFF file"),
                b".snd" => Some("an AU file"),
                b"RIFF" if got == 12 => Some("a RIFF file that is not WAV"),
                [0x1A, 0x45, 0xDF, 0xA3] => Some("a WebM or Matroska file"),
                _ if got == 12 && &head[4..8] == b"ftyp" => Some("an MP4 or M4A file"),
                _ => None,
            };
            if let Some(what) = other {
                return Err(invalid(format!("this is {what}; only WAV and raw PCM are read (convert it first: ffmpeg -i FILE -f wav -)")));
            }
            self.ready.extend_from_slice(&head[..got]);
            // An MP3 file without a tag starts with a frame; raw PCM can
            // start with the same two bytes, so the frame after it is
            // looked for as well.
            if let Some(length) = mp3_frame_length(&head[..got]) {
                let mut more = vec![0u8; length + 4 - got];
                let n = self.read_full(&mut more)?;
                self.ready.extend_from_slice(&more[..n]);
                if n == more.len() && mp3_frame_length(&self.ready[length..]).is_some() {
                    return Err(invalid("this is an MP3 file; only WAV and raw PCM are read (convert it first: ffmpeg -i FILE -f wav -)"));
                }
            }
            self.kind = Kind::Raw;
            return Ok(());
        }
        let mut format: Option<Format> = None;
        loop {
            let mut chunk = [0u8; 8];
            if self.read_full(&mut chunk)? < 8 {
                return Err(invalid("WAV file has no audio data"));
            }
            let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            match &chunk[..4] {
                b"fmt " => {
                    if !(16..=4096).contains(&size) {
                        return Err(invalid("WAV format description has an impossible size"));
                    }
                    let mut f = vec![0u8; size as usize + (size as usize & 1)];
                    if self.read_full(&mut f)? < f.len() {
                        return Err(invalid("WAV file ends inside its header"));
                    }
                    let mut tag = u16::from_le_bytes([f[0], f[1]]);
                    let channels = u16::from_le_bytes([f[2], f[3]]);
                    let sample_rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                    let bits = u16::from_le_bytes([f[14], f[15]]);
                    // "Extensible": the real format is in the sub-format field.
                    if tag == 0xFFFE && f.len() >= 26 {
                        tag = u16::from_le_bytes([f[24], f[25]]);
                    }
                    let encoding = match (tag, bits) {
                        (1, 8) => Encoding::Unsigned8,
                        (1, 16 | 24 | 32) => Encoding::Int(bits as u8),
                        (3, 32) => Encoding::Float32,
                        (3, 64) => Encoding::Float64,
                        (6, 8) => Encoding::ALaw,
                        (7, 8) => Encoding::MuLaw,
                        _ => {
                            return Err(invalid(format!(
                                "unsupported WAV encoding (format {tag}, {bits} bits)"
                            )))
                        }
                    };
                    if channels == 0 || channels > 64 {
                        return Err(invalid(format!("unsupported WAV channel count {channels}")));
                    }
                    if !(4_000..=384_000).contains(&sample_rate) {
                        return Err(invalid(format!(
                            "unsupported WAV sample rate {sample_rate}"
                        )));
                    }
                    format = Some(Format {
                        sample_rate,
                        channels,
                        bits,
                        encoding,
                    });
                }
                b"data" => {
                    let format =
                        format.ok_or_else(|| invalid("WAV audio data comes before its format"))?;
                    // Writers that stream do not know the size: they leave
                    // zero or all ones, and the data runs to the end.
                    let left = if size == 0 || size >= 0xFFFF_FFF0 {
                        None
                    } else {
                        Some(size)
                    };
                    let resampler =
                        (format.sample_rate != RATE).then(|| Resampler::new(format.sample_rate));
                    self.format = Some(format);
                    self.kind = Kind::Wav {
                        format,
                        left,
                        resampler,
                        carry: Vec::new(),
                    };
                    return Ok(());
                }
                _ => self.skip(size + (size & 1))?,
            }
        }
    }

    /// Convert more input into `ready`. Returns false at the end.
    fn fill(&mut self) -> io::Result<bool> {
        if matches!(self.kind, Kind::Unknown) {
            self.begin()?;
            if !self.ready.is_empty() {
                return Ok(true);
            }
        }
        let mut input = [0u8; 16_384];
        let want = match &self.kind {
            Kind::Wav {
                left: Some(left), ..
            } => (*left).min(input.len() as u64) as usize,
            _ => input.len(),
        };
        let got = if want == 0 {
            0
        } else {
            loop {
                match self.inner.read(&mut input[..want]) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    other => break other?,
                }
            }
        };
        let Kind::Wav {
            format,
            left,
            resampler,
            carry,
        } = &mut self.kind
        else {
            self.ready.extend_from_slice(&input[..got]);
            return Ok(got > 0);
        };
        if let Some(left) = left {
            *left -= got as u64;
        }
        let end = got == 0;
        carry.extend_from_slice(&input[..got]);
        let frame = format.frame_bytes();
        let frames = carry.len() / frame;
        let width = usize::from(format.bits / 8);
        let mut mono = Vec::with_capacity(frames);
        for f in carry[..frames * frame].chunks_exact(frame) {
            let sum: f32 = f
                .chunks_exact(width)
                .map(|s| sample(s, format.encoding))
                .sum();
            mono.push(sum / f32::from(format.channels));
        }
        carry.drain(..frames * frame);
        let out = match resampler {
            Some(r) => {
                let mut out = Vec::with_capacity(mono.len());
                r.push(&mono, end, &mut out);
                out
            }
            None => mono,
        };
        for s in out {
            let v = (f64::from(s) * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
            self.ready.extend_from_slice(&v.to_le_bytes());
        }
        Ok(!end)
    }
}

impl<R: Read> Read for Audio<R> {
    /// Fills `buf` whenever that much audio is left, so that a caller
    /// asking for whole chunks gets whole chunks.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut done = 0;
        while done < buf.len() {
            if self.taken == self.ready.len() {
                if self.ended {
                    break;
                }
                self.ready.clear();
                self.taken = 0;
                match self.fill() {
                    Ok(true) => {}
                    Ok(false) => self.ended = true,
                    // What was converted before the error is handed out
                    // first; the error comes with the next call.
                    Err(e) if done == 0 => return Err(e),
                    Err(e) => {
                        self.failed = Some(e);
                        self.ended = true;
                        break;
                    }
                }
                continue;
            }
            let n = (buf.len() - done).min(self.ready.len() - self.taken);
            buf[done..done + n].copy_from_slice(&self.ready[self.taken..self.taken + n]);
            self.taken += n;
            done += n;
        }
        if done == 0 {
            if let Some(e) = self.failed.take() {
                return Err(e);
            }
        }
        Ok(done)
    }
}
