//! Byte-level encoding and decoding of the S3 framing and protobuf messages.
//!
//! Field numbers and values reproduce the inspected revision12 implementation
//! exactly; see `docs/protocol.md`. Names are descriptive, not a Google schema.

use crate::error::{Error, Result};
use std::io::{self, Read};

/// Sent once at the start of the `/up` body, before the first length prefix.
pub const PREAMBLE: [u8; 10] = [0x00, 0x00, 0xc5, 0x48, 0x23, 0x2a, 0xf5, 0xc8, 0x05, 0xff];
/// Largest accepted frame or protobuf message (4 MiB).
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
/// 100 ms of 16 kHz mono s16le PCM.
pub const CHUNK_BYTES: usize = 3200;
/// PCM bytes per second (16,000 samples x 2 bytes).
pub const BYTES_PER_SECOND: u64 = 32_000;
/// Maximum fields accepted in one protobuf message.
pub const MAX_FIELDS: usize = 16_384;
/// Maximum consecutive zero-length response frames.
pub const MAX_EMPTY_FRAMES: u32 = 4096;
/// The framed end-of-audio message: `F(I(2,1) || I(3,1))`.
pub const END_FRAME: [u8; 8] = [0x00, 0x00, 0x00, 0x04, 0x10, 0x01, 0x18, 0x01];

const MAX_FIELD_NUMBER: u64 = 536_870_911;

// ---------------------------------------------------------------- encoding

/// Append an unsigned protobuf varint.
pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// `I(tag, n)`: wire type 0.
pub fn put_integer(out: &mut Vec<u8>, number: u64, value: u64) {
    put_varint(out, number << 3);
    put_varint(out, value);
}

/// `B(tag, x)`: wire type 2.
pub fn put_blob(out: &mut Vec<u8>, number: u64, bytes: &[u8]) {
    put_varint(out, (number << 3) | 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn nested(build: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut v = Vec::new();
    build(&mut v);
    v
}

/// The values sent in the configuration message and the request paths.
/// The default is exactly what the recovered revision12 implementation
/// sends. If the service changes, or to try another locale, an application
/// can supply different values as data instead of shipping new code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Recognition locale, such as `en_US`.
    pub locale: String,
    /// Client metadata, fields 2, 8, 9, 11 and 16 of block 294000.
    pub client: String,
    pub os: String,
    pub device: String,
    pub model: String,
    pub application: String,
    /// Integer settings of block 294500 as (field number, value), in order.
    pub settings: Vec<(u32, u64)>,
    /// Request paths; `?pair=` is appended.
    pub up_path: String,
    pub down_path: String,
    /// Seconds of silence sent after the last audio, when the profile sets
    /// it (key `trailing_silence`); otherwise the session option decides.
    pub trailing_silence: Option<std::time::Duration>,
    /// Whether quieter speech is raised towards the loudest before it is
    /// sent, when the profile says (key `steady_level`, `on` or `off`);
    /// otherwise the session option decides.
    pub steady_level: Option<bool>,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            locale: "en_US".into(),
            client: "voice-access".into(),
            os: "Android".into(),
            device: "E4810 dictation test".into(),
            model: "E4810".into(),
            application: "com.google.android.apps.accessibility.voiceaccess".into(),
            settings: vec![(3, 5), (5, 1), (7, 0), (13, 0), (20, 1), (21, 1)],
            up_path: "/m/voice-search/up".into(),
            down_path: "/m/voice-search/down".into(),
            trailing_silence: None,
            steady_level: None,
        }
    }
}

impl Profile {
    /// Parse `key = value` lines (`#` starts a comment). Keys not given keep
    /// their default. `settings` is a list such as `3:5 5:1 7:0`.
    pub fn parse(text: &str) -> std::result::Result<Profile, String> {
        Self::parse_lines(text.lines().enumerate())
    }

    /// Several profiles in one text, separated by lines holding only `---`:
    /// the first is the primary profile, the rest are fallbacks tried in
    /// order (`Options::fallback_profiles`). Each starts from the defaults.
    /// Errors give the line number within the whole text.
    pub fn parse_list(text: &str) -> std::result::Result<Vec<Profile>, String> {
        let mut out = Vec::new();
        let mut section = Vec::new();
        for (number, line) in text.lines().enumerate() {
            if line.trim() == "---" {
                out.push(Self::parse_lines(section.drain(..))?);
            } else {
                section.push((number, line));
            }
        }
        out.push(Self::parse_lines(section.into_iter())?);
        Ok(out)
    }

    fn parse_lines<'a>(
        lines: impl Iterator<Item = (usize, &'a str)>,
    ) -> std::result::Result<Profile, String> {
        let mut p = Profile::default();
        for (number, line) in lines {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or(format!("line {}: expected key = value", number + 1))?;
            let value = value.trim();
            let safe = |v: &str| {
                v.chars()
                    .all(|c| c.is_ascii_graphic() && !matches!(c, '?' | '#'))
            };
            match key.trim() {
                "locale" => p.locale = value.to_owned(),
                "client" => p.client = value.to_owned(),
                "os" => p.os = value.to_owned(),
                "device" => p.device = value.to_owned(),
                "model" => p.model = value.to_owned(),
                "application" => p.application = value.to_owned(),
                "up_path" | "down_path" if !(value.starts_with('/') && safe(value)) => {
                    return Err(format!(
                        "line {}: a path must start with / and contain no spaces or ?",
                        number + 1
                    ));
                }
                "up_path" => p.up_path = value.to_owned(),
                "down_path" => p.down_path = value.to_owned(),
                "trailing_silence" => {
                    let seconds: f32 = value
                        .parse()
                        .ok()
                        .filter(|s: &f32| (0.0..=30.0).contains(s))
                        .ok_or(format!(
                            "line {}: trailing_silence must be seconds from 0 to 30",
                            number + 1
                        ))?;
                    p.trailing_silence = Some(std::time::Duration::from_secs_f32(seconds));
                }
                "steady_level" => {
                    p.steady_level = Some(match value {
                        "on" => true,
                        "off" => false,
                        _ => {
                            return Err(format!(
                                "line {}: steady_level must be on or off",
                                number + 1
                            ))
                        }
                    });
                }
                "settings" => {
                    p.settings = value
                        .split_whitespace()
                        .map(|pair| {
                            let (n, v) = pair.split_once(':')?;
                            let n: u32 =
                                n.parse().ok().filter(|n| (1..=536_870_911).contains(n))?;
                            Some((n, v.parse().ok()?))
                        })
                        .collect::<Option<Vec<_>>>()
                        .ok_or(format!(
                            "line {}: settings must look like 3:5 5:1",
                            number + 1
                        ))?;
                }
                other => return Err(format!("line {}: unknown key {other:?}", number + 1)),
            }
        }
        Ok(p)
    }
}

/// The configuration message with the exact revision12 field values.
/// `request_id` is a dashed UUID v4 string (36 characters).
pub fn header(request_id: &str) -> Vec<u8> {
    header_for(&Profile::default(), request_id)
}

/// The configuration message for a given profile.
pub fn header_for(profile: &Profile, request_id: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(232);
    put_blob(&mut out, 1, b"recognizer");
    put_integer(&mut out, 2, 1);
    put_blob(
        &mut out,
        293_100,
        &nested(|a| {
            a.push(0x15); // field 2, wire type 5
            a.extend_from_slice(&16000.0f32.to_le_bytes());
            put_integer(a, 3, 0);
            put_integer(a, 4, 1);
        }),
    );
    put_blob(
        &mut out,
        294_000,
        &nested(|m| {
            put_blob(m, 1, b"");
            put_blob(m, 2, profile.client.as_bytes());
            put_blob(m, 8, profile.os.as_bytes());
            put_blob(m, 9, profile.device.as_bytes());
            put_blob(m, 11, profile.model.as_bytes());
            put_blob(m, 16, profile.application.as_bytes());
        }),
    );
    put_blob(
        &mut out,
        293_000,
        &nested(|l| {
            put_blob(
                l,
                2,
                &nested(|inner| {
                    put_blob(inner, 1, profile.locale.as_bytes());
                    put_integer(inner, 2, 2);
                }),
            );
        }),
    );
    put_blob(
        &mut out,
        294_500,
        &nested(|s| {
            for &(n, v) in &profile.settings {
                put_integer(s, u64::from(n), v);
            }
        }),
    );
    put_blob(
        &mut out,
        27_423_252,
        &nested(|r| put_blob(r, 1, request_id.as_bytes())),
    );
    put_blob(&mut out, 77_499_489, &nested(|z| put_integer(z, 1, 0)));
    out
}

/// `F(x)`: four-byte big-endian length prefix plus payload.
pub fn frame(payload: &[u8]) -> Result<Vec<u8>> {
    if payload.len() > MAX_FRAME {
        return Err(Error::protocol("frame exceeds 4 MiB"));
    }
    let mut out = Vec::with_capacity(payload.len() + 4);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// `F(I(2,1) || B(293101, B(1, pcm)))` for one nonempty, even-length chunk.
pub fn audio_frame(pcm: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    audio_frame_into(&mut out, pcm)?;
    Ok(out)
}

fn varint_len(mut value: u64) -> usize {
    let mut n = 1;
    while value >= 0x80 {
        value >>= 7;
        n += 1;
    }
    n
}

/// As [`audio_frame`], written into `out` (cleared first), so that one
/// buffer serves a whole recording and the samples are copied once.
pub fn audio_frame_into(out: &mut Vec<u8>, pcm: &[u8]) -> Result<()> {
    if pcm.is_empty() || pcm.len() % 2 != 0 {
        return Err(Error::protocol(
            "audio chunk must contain whole signed 16-bit samples",
        ));
    }
    let inner = 1 + varint_len(pcm.len() as u64) + pcm.len();
    let payload = 2 + varint_len((293_101 << 3) | 2) + varint_len(inner as u64) + inner;
    if payload > MAX_FRAME {
        return Err(Error::protocol("frame exceeds 4 MiB"));
    }
    out.clear();
    out.reserve(payload + 4);
    out.extend_from_slice(&(payload as u32).to_be_bytes());
    put_integer(out, 2, 1);
    put_varint(out, (293_101 << 3) | 2);
    put_varint(out, inner as u64);
    put_blob(out, 1, pcm);
    debug_assert_eq!(out.len(), payload + 4);
    Ok(())
}

/// The opening of the `/up` body: preamble plus the framed header.
pub fn upload_prefix(request_id: &str) -> Vec<u8> {
    upload_prefix_for(&Profile::default(), request_id)
}

/// As [`upload_prefix`], for a given profile.
pub fn upload_prefix_for(profile: &Profile, request_id: &str) -> Vec<u8> {
    let mut out = PREAMBLE.to_vec();
    out.extend_from_slice(&frame(&header_for(profile, request_id)).expect("header is small"));
    out
}

// ---------------------------------------------------------------- decoding

/// Decoded protobuf field value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    /// Wire type 0.
    Varint(u64),
    /// Wire types 1 (8 bytes), 2 (length-delimited) and 5 (4 bytes).
    Bytes(&'a [u8]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field<'a> {
    pub number: u32,
    pub wire: u8,
    pub value: Value<'a>,
}

/// Read one varint at `*offset`, advancing it.
pub fn read_varint(data: &[u8], offset: &mut usize) -> Result<u64> {
    let mut value: u64 = 0;
    let mut shift = 0u32;
    while shift < 64 {
        let Some(&byte) = data.get(*offset) else {
            return Err(Error::protocol("truncated protobuf varint"));
        };
        *offset += 1;
        if shift == 63 && byte & 0xfe != 0 {
            return Err(Error::protocol("protobuf varint overflow"));
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Ok(value);
        }
        shift += 7;
    }
    Err(Error::protocol("invalid protobuf varint"))
}

/// Split one protobuf message into fields, validating every tag and length.
pub fn fields(data: &[u8]) -> Result<Vec<Field<'_>>> {
    if data.len() > MAX_FRAME {
        return Err(Error::protocol("protobuf message exceeds 4 MiB"));
    }
    let mut offset = 0usize;
    let mut out = Vec::new();
    while offset < data.len() {
        let tag = read_varint(data, &mut offset)?;
        let number = tag >> 3;
        let wire = (tag & 7) as u8;
        if !(1..=MAX_FIELD_NUMBER).contains(&number) || out.len() >= MAX_FIELDS {
            return Err(Error::protocol("invalid protobuf field count or number"));
        }
        let value = match wire {
            0 => Value::Varint(read_varint(data, &mut offset)?),
            1 | 2 | 5 => {
                let size = match wire {
                    2 => read_varint(data, &mut offset)?,
                    1 => 8,
                    _ => 4,
                };
                if size > (data.len() - offset) as u64 {
                    return Err(Error::protocol("truncated protobuf field"));
                }
                let size = size as usize;
                let bytes = &data[offset..offset + size];
                offset += size;
                Value::Bytes(bytes)
            }
            other => {
                return Err(Error::protocol(format!(
                    "unsupported protobuf wire type {other}"
                )));
            }
        };
        out.push(Field {
            number: number as u32,
            wire,
            value,
        });
    }
    Ok(out)
}

/// All length-delimited (wire type 2) values for `number`.
pub fn blobs<'a>(message: &[Field<'a>], number: u32) -> Vec<&'a [u8]> {
    message
        .iter()
        .filter(|f| f.number == number && f.wire == 2)
        .filter_map(|f| match f.value {
            Value::Bytes(b) => Some(b),
            Value::Varint(_) => None,
        })
        .collect()
}

fn first_text(message: &[Field<'_>], number: u32) -> Result<String> {
    match blobs(message, number).first() {
        Some(b) => std::str::from_utf8(b)
            .map(str::to_owned)
            .map_err(|_| Error::protocol("invalid UTF-8 in transcript")),
        None => Ok(String::new()),
    }
}

/// One stretch of speech the service committed as a unit. It closes a
/// segment where the speaker pauses, so the gap between one segment's end
/// and the next one's start is the length of that pause.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Segment {
    pub text: String,
    /// Where the segment starts and ends in the audio sent.
    pub start: Option<std::time::Duration>,
    pub end: Option<std::time::Duration>,
    /// The service's confidence in `text`, 0 to 1.
    pub confidence: Option<f32>,
    /// Other readings the service considered, most likely first.
    pub alternatives: Vec<Alternative>,
}

/// Another reading of a [`Segment`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Alternative {
    pub text: String,
    pub confidence: Option<f32>,
}

/// At most this many other readings are kept per segment.
pub const MAX_ALTERNATIVES: usize = 16;

fn varint_field(message: &[Field<'_>], number: u32) -> Option<u64> {
    message.iter().find_map(|f| match f.value {
        Value::Varint(v) if f.number == number && f.wire == 0 => Some(v),
        _ => None,
    })
}

fn float_field(message: &[Field<'_>], number: u32) -> Option<f32> {
    message.iter().find_map(|f| match f.value {
        Value::Bytes(b) if f.number == number && f.wire == 5 && b.len() == 4 => {
            Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]])).filter(|v| v.is_finite())
        }
        _ => None,
    })
}

fn double_field(message: &[Field<'_>], number: u32) -> Option<f64> {
    message.iter().find_map(|f| match f.value {
        Value::Bytes(b) if f.number == number && f.wire == 1 && b.len() == 8 => {
            let mut raw = [0u8; 8];
            raw.copy_from_slice(b);
            Some(f64::from_le_bytes(raw)).filter(|v| v.is_finite())
        }
        _ => None,
    })
}

/// Incremental response decoder: feed it complete frame payloads.
#[derive(Debug, Default)]
pub struct ResultDecoder {
    committed: Vec<String>,
    /// The committed segments with their times, confidence and other
    /// readings; `committed_text` is their texts joined with spaces.
    pub segments: Vec<Segment>,
    /// When set, receives before each partial result the number of words
    /// at its start that the service marks as settled: committed segments
    /// and the settled part of the current draft. The rest may still change.
    pub settled_words: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    /// When set, receives before each partial result how far into the
    /// audio it reaches, in microseconds (when the service says).
    pub audio_micros: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// Silence that was sent in front of the audio: taken off every
    /// position and time, which then count from the audio's own beginning.
    pub lead_micros: u64,
    empty_frames: u32,
    /// Response fields this decoder does not use, as (nesting level, field
    /// number, wire type). Level 0 is the frame, 1 the recognition envelope,
    /// 2 an event, 3 a committed segment or partial block. New entries
    /// appearing over time show the service adding fields.
    pub unused_fields: std::collections::BTreeSet<(u8, u32, u8)>,
}

impl ResultDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Committed text so far, segments joined with one space.
    pub fn committed_text(&self) -> String {
        self.committed.join(" ")
    }

    /// Process one frame payload. Calls `on_partial` with each display
    /// hypothesis (committed prefix + current draft). Returns
    /// `Ok(Some(final_text))` once the server reports completion.
    pub fn feed(
        &mut self,
        payload: &[u8],
        on_partial: &mut dyn FnMut(&str) -> Result<()>,
    ) -> Result<Option<String>> {
        if payload.is_empty() {
            self.empty_frames += 1;
            if self.empty_frames > MAX_EMPTY_FRAMES {
                return Err(Error::protocol("empty response flood"));
            }
            return Ok(None);
        }
        self.empty_frames = 0;
        let message = fields(payload)?;
        let mut note = |level: u8, list: &[Field<'_>], used: &[u32]| {
            for f in list {
                if !used.contains(&f.number) {
                    self.unused_fields.insert((level, f.number, f.wire));
                }
            }
        };
        note(0, &message, &[1, 1_253_625]);
        for recognition in blobs(&message, 1_253_625) {
            let envelope = fields(recognition)?;
            note(1, &envelope, &[1]);
            for event in blobs(&envelope, 1) {
                let result = fields(event)?;
                note(2, &result, &[3, 4]);
                for segment in blobs(&result, 3) {
                    let segment = fields(segment)?;
                    note(3, &segment, &[1, 2, 3]);
                    let readings = blobs(&segment, 3);
                    if let Some(first) = readings.first() {
                        let first = fields(first)?;
                        let text = first_text(&first, 1)?;
                        let text = text.trim();
                        if !text.is_empty() {
                            self.committed.push(text.to_owned());
                            // Times, confidence and other readings are extras:
                            // whatever is missing or malformed is left out.
                            let lead = self.lead_micros;
                            let micros = |n| {
                                varint_field(&segment, n).map(|t| {
                                    std::time::Duration::from_micros(t.saturating_sub(lead))
                                })
                            };
                            let alternatives = readings[1..]
                                .iter()
                                .take(MAX_ALTERNATIVES)
                                .filter_map(|r| {
                                    let r = fields(r).ok()?;
                                    let text = first_text(&r, 1).ok()?.trim().to_owned();
                                    (!text.is_empty()).then(|| Alternative {
                                        text,
                                        confidence: float_field(&r, 2),
                                    })
                                })
                                .collect();
                            self.segments.push(Segment {
                                text: text.to_owned(),
                                start: micros(1),
                                end: micros(2),
                                confidence: float_field(&first, 2),
                                alternatives,
                            });
                        }
                    }
                }
                let mut draft = String::new();
                // The service marks each token of a draft as settled (0.9)
                // or still open to change (0.01); the settled ones come first.
                let (mut settled_draft, mut open) = (0, false);
                // How far into the audio this result reaches.
                let mut reaches = self
                    .segments
                    .last()
                    .and_then(|s| s.end)
                    .map(|d| d.as_micros() as u64);
                for partial in blobs(&result, 4) {
                    let partial = fields(partial)?;
                    reaches = varint_field(&partial, 3)
                        .map(|t| t.saturating_sub(self.lead_micros))
                        .or(reaches);
                    for token in blobs(&partial, 1) {
                        let token = fields(token)?;
                        draft.push_str(&first_text(&token, 1)?);
                        open |= !double_field(&token, 2).is_some_and(|stability| stability >= 0.5);
                        if !open {
                            settled_draft = draft.len();
                        }
                    }
                }
                let settled_words = self
                    .committed
                    .iter()
                    .map(|c| c.split_whitespace().count())
                    .sum::<usize>()
                    + draft[..settled_draft].split_whitespace().count();
                let draft = draft.trim();
                let mut text = self.committed.join(" ");
                if !draft.is_empty() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(draft);
                }
                if !text.is_empty() {
                    if let Some(shared) = &self.settled_words {
                        shared.store(settled_words, std::sync::atomic::Ordering::SeqCst);
                    }
                    if let (Some(shared), Some(micros)) = (&self.audio_micros, reaches) {
                        shared.store(micros, std::sync::atomic::Ordering::SeqCst);
                    }
                    on_partial(&text)?;
                }
            }
        }
        let status = message.iter().find_map(|f| match (f.number, f.value) {
            (1, Value::Varint(v)) if f.wire == 0 => Some(v),
            _ => None,
        });
        match status {
            Some(1) => Ok(Some(self.committed_text())),
            Some(s @ (2 | 3)) => Err(Error::protocol(format!(
                "server rejected recognition: status={s}"
            ))),
            _ => Ok(None),
        }
    }
}

fn read_exact_or_incomplete<R: Read + ?Sized>(src: &mut R, buf: &mut [u8]) -> Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        match src.read(&mut buf[filled..]) {
            Ok(0) => {
                return Err(Error::protocol(
                    "incomplete recognition response (EOF before completion)",
                ))
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Read framed responses from `src` until completion. EOF before a
/// completion status is an error.
pub fn read_results<R: Read + ?Sized>(
    src: &mut R,
    on_partial: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<String> {
    read_results_into(src, &mut ResultDecoder::new(), on_partial)
}

/// As [`read_results`], keeping the decoder so its `unused_fields` can be
/// inspected afterwards (also after an error).
pub fn read_results_into<R: Read + ?Sized>(
    src: &mut R,
    decoder: &mut ResultDecoder,
    on_partial: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<String> {
    let mut len = [0u8; 4];
    let mut payload = Vec::new();
    loop {
        read_exact_or_incomplete(src, &mut len)?;
        let size = u32::from_be_bytes(len) as usize;
        if size > MAX_FRAME {
            return Err(Error::protocol(format!(
                "invalid response frame size: {size}"
            )));
        }
        payload.resize(size, 0);
        read_exact_or_incomplete(src, &mut payload)?;
        if let Some(text) = decoder.feed(&payload, on_partial)? {
            return Ok(text);
        }
    }
}
