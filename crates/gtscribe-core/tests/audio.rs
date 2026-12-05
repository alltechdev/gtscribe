//! WAV reading and conversion to 16 kHz mono, offline.

use gtscribe_core::audio::{Audio, RATE};
use std::io::Read;

fn wav(
    tag: u16,
    channels: u16,
    rate: u32,
    bits: u16,
    data: &[u8],
    extra_chunk: bool,
    size: Option<u32>,
) -> Vec<u8> {
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    if extra_chunk {
        // An odd-sized chunk before the format, padded to an even length.
        out.extend_from_slice(b"LIST\x05\0\0\0abcde\0");
    }
    out.extend_from_slice(b"fmt \x10\0\0\0");
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * u32::from(bits / 8)).to_le_bytes());
    out.extend_from_slice(&(channels * bits / 8).to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.unwrap_or(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

fn decode(bytes: &[u8]) -> std::io::Result<Vec<i16>> {
    let mut out = Vec::new();
    Audio::new(bytes).read_to_end(&mut out)?;
    assert_eq!(out.len() % 2, 0);
    Ok(out
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect())
}

/// One byte per read, as a slow pipe would deliver.
struct Trickle<'a>(&'a [u8]);
impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.len().min(1).min(buf.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

fn tone(rate: u32, hz: f64, seconds: f64, amplitude: f64) -> Vec<f64> {
    (0..(f64::from(rate) * seconds) as usize)
        .map(|i| amplitude * (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(rate)).sin())
        .collect()
}

fn s16(samples: &[f64]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|s| ((s * 32767.0).round() as i16).to_le_bytes())
        .collect()
}

fn rms(samples: &[i16]) -> f64 {
    (samples
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / samples.len().max(1) as f64)
        .sqrt()
}

#[test]
fn raw_pcm_passes_through_untouched() {
    let raw: Vec<u8> = (0..10_001u32).map(|i| (i * 7) as u8).collect();
    let mut out = Vec::new();
    let mut audio = Audio::new(&raw[..]);
    audio.read_to_end(&mut out).unwrap();
    assert_eq!(out, raw);
    assert!(audio.format().is_none());
    // Shorter than a WAV header, and empty.
    for short in [&b"RIF"[..], b"", b"RIFFxxxxWAV", b"ID", b"\0\0ftyp"] {
        let mut out = Vec::new();
        Audio::new(short).read_to_end(&mut out).unwrap();
        assert_eq!(out, short);
    }
}

#[test]
fn wav_at_16k_mono_is_the_samples_themselves() {
    let samples: Vec<i16> = (0..5000)
        .map(|i| ((i * 37) % 20_000 - 10_000) as i16)
        .collect();
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    for extra in [false, true] {
        assert_eq!(
            decode(&wav(1, 1, RATE, 16, &data, extra, None)).unwrap(),
            samples
        );
    }
    // A streamed file: the size is not filled in, the data runs to the end.
    assert_eq!(
        decode(&wav(1, 1, RATE, 16, &data, false, Some(0))).unwrap(),
        samples
    );
    assert_eq!(
        decode(&wav(1, 1, RATE, 16, &data, false, Some(u32::MAX))).unwrap(),
        samples
    );
    // Bytes after the data chunk are not audio.
    let mut with_tail = wav(1, 1, RATE, 16, &data, false, None);
    with_tail.extend_from_slice(b"LIST\x04\0\0\0tail");
    assert_eq!(decode(&with_tail).unwrap(), samples);
    // The same through a reader that gives one byte at a time.
    let file = wav(1, 1, RATE, 16, &data, true, None);
    let mut out = Vec::new();
    let mut audio = Audio::new(Trickle(&file));
    audio.read_to_end(&mut out).unwrap();
    assert_eq!(out, data);
    let format = audio.format().unwrap();
    assert_eq!(
        (format.sample_rate, format.channels, format.bits),
        (RATE, 1, 16)
    );
}

#[test]
fn sample_formats_and_channels() {
    // The same ramp in every encoding gives the same 16-bit samples.
    let ramp: Vec<f64> = (0..2000)
        .map(|i| (f64::from(i) / 1000.0 - 1.0) * 0.9)
        .collect();
    let want: Vec<i16> = ramp.iter().map(|s| (s * 32768.0).round() as i16).collect();
    let close = |got: &[i16], tolerance: i32| {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(&want) {
            assert!(
                (i32::from(*g) - i32::from(*w)).abs() <= tolerance,
                "{g} vs {w}"
            );
        }
    };
    let u8s: Vec<u8> = ramp
        .iter()
        .map(|s| ((s * 128.0).round() + 128.0) as u8)
        .collect();
    close(
        &decode(&wav(1, 1, RATE, 8, &u8s, false, None)).unwrap(),
        300,
    );
    let i24: Vec<u8> = ramp
        .iter()
        .flat_map(|s| ((s * 8_388_608.0).round() as i32).to_le_bytes()[..3].to_vec())
        .collect();
    close(&decode(&wav(1, 1, RATE, 24, &i24, false, None)).unwrap(), 1);
    let i32s: Vec<u8> = ramp
        .iter()
        .flat_map(|s| ((s * 2_147_483_648.0).round() as i32).to_le_bytes())
        .collect();
    close(
        &decode(&wav(1, 1, RATE, 32, &i32s, false, None)).unwrap(),
        1,
    );
    let f32s: Vec<u8> = ramp
        .iter()
        .flat_map(|s| (*s as f32).to_le_bytes())
        .collect();
    close(
        &decode(&wav(3, 1, RATE, 32, &f32s, false, None)).unwrap(),
        1,
    );
    let f64s: Vec<u8> = ramp.iter().flat_map(|s| s.to_le_bytes()).collect();
    close(
        &decode(&wav(3, 1, RATE, 64, &f64s, false, None)).unwrap(),
        1,
    );
    // Floating point beyond full scale is clipped, not wrapped.
    let loud: Vec<u8> = [2.5f32, -3.0]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect();
    assert_eq!(
        decode(&wav(3, 1, RATE, 32, &loud, false, None)).unwrap(),
        [32767, -32768]
    );

    // Stereo: the two channels are averaged; opposite channels cancel.
    let stereo: Vec<u8> = [(1000i16, 3000i16), (-500, 500), (32767, 32767)]
        .iter()
        .flat_map(|(l, r)| [l.to_le_bytes(), r.to_le_bytes()].concat())
        .collect();
    assert_eq!(
        decode(&wav(1, 2, RATE, 16, &stereo, false, None)).unwrap(),
        [2000, 0, 32767]
    );
    // A last frame cut in half is dropped.
    assert_eq!(
        decode(&wav(1, 2, RATE, 16, &stereo[..10], false, Some(0))).unwrap(),
        [2000, 0]
    );
}

#[test]
fn telephone_encodings() {
    // Known values of the two telephone codes (ITU-T G.711).
    let mulaw = decode(&wav(7, 1, RATE, 8, &[0xFF, 0x7F, 0x00, 0x80], false, None)).unwrap();
    assert_eq!(mulaw, [0, 0, -32124, 32124]);
    let alaw = decode(&wav(6, 1, RATE, 8, &[0xD5, 0x55, 0xAA, 0x2A], false, None)).unwrap();
    assert_eq!(alaw, [8, -8, 32256, -32256]);
}

#[test]
fn other_rates_become_16k() {
    // 44,056 and 47,999 Hz have no short cycle of filter positions.
    for rate in [
        8_000u32, 11_025, 22_050, 44_100, 48_000, 96_000, 44_056, 47_999, 12_345,
    ] {
        // A 440 Hz tone keeps its length, level and pitch.
        let got = decode(&wav(
            1,
            1,
            rate,
            16,
            &s16(&tone(rate, 440.0, 1.0, 0.5)),
            false,
            None,
        ))
        .unwrap();
        assert!(
            (got.len() as i64 - 16_000).abs() <= 1,
            "{rate}: {} samples",
            got.len()
        );
        let body = &got[1000..15_000];
        let level = rms(body) / (0.5 * 32767.0 / 2f64.sqrt());
        assert!((level - 1.0).abs() < 0.01, "{rate}: level {level}");
        let crossings = body.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!(
            (crossings as i64 - 385).abs() <= 1,
            "{rate}: {crossings} cycles in 0.875 s"
        );
        // Against the ideal tone at 16 kHz, sample by sample.
        let ideal = tone(RATE, 440.0, 1.0, 0.5);
        let worst = body
            .iter()
            .zip(&ideal[1000..15_000])
            .map(|(g, w)| (f64::from(*g) / 32767.0 - w).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.004, "{rate}: off by {worst}");
    }
    // What 16 kHz cannot carry is removed, not folded down into the speech
    // band: 12 kHz in a 48 kHz file would otherwise come out as 4 kHz.
    let got = decode(&wav(
        1,
        1,
        48_000,
        16,
        &s16(&tone(48_000, 12_000.0, 1.0, 0.5)),
        false,
        None,
    ))
    .unwrap();
    assert!(
        rms(&got[1000..15_000]) < 0.002 * 32767.0,
        "12 kHz left at {}",
        rms(&got[1000..15_000])
    );
    // Just inside the band it is kept.
    let got = decode(&wav(
        1,
        1,
        48_000,
        16,
        &s16(&tone(48_000, 6_000.0, 1.0, 0.5)),
        false,
        None,
    ))
    .unwrap();
    assert!(rms(&got[1000..15_000]) > 0.34 * 32767.0);
    // Reading in tiny pieces gives exactly the same samples.
    let file = wav(
        1,
        2,
        44_100,
        16,
        &s16(&tone(44_100, 300.0, 0.2, 0.3)),
        false,
        None,
    );
    let whole = decode(&file).unwrap();
    let mut bytes = Vec::new();
    Audio::new(Trickle(&file)).read_to_end(&mut bytes).unwrap();
    let trickled: Vec<i16> = bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(whole, trickled);
}

#[test]
fn files_that_cannot_be_read_say_why() {
    let message = |bytes: &[u8]| decode(bytes).unwrap_err().to_string();
    assert!(message(&wav(2, 1, RATE, 4, &[0; 8], false, None)).contains("unsupported WAV encoding"));
    assert!(
        message(&wav(1, 1, RATE, 12, &[0; 8], false, None)).contains("unsupported WAV encoding")
    );
    assert!(message(&wav(1, 0, RATE, 16, &[0; 8], false, None)).contains("channel count"));
    assert!(message(&wav(1, 1, 100, 16, &[0; 8], false, None)).contains("sample rate"));
    assert!(message(b"RIFF\0\0\0\0WAVEdata\x04\0\0\0abcd").contains("before its format"));
    assert!(message(b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0").contains("ends inside its header"));
    assert!(message(b"RIFF\0\0\0\0WAVE").contains("no audio data"));
    assert!(message(b"RIFF\0\0\0\0WAVEfmt \xff\xff\xff\xff").contains("impossible size"));
    // Other formats are named, not sent as noise.
    for (start, what) in [
        (&b"ID3\x04\0\0\0\0\0\x23TSSE"[..], "an MP3 file"),
        (b"OggS\0\x02\0\0\0\0\0\0\0\0", "an Ogg file"),
        (b"fLaC\0\0\0\x22\x10\0\x10\0\0\0", "a FLAC file"),
        (b"\0\0\0\x20ftypM4A \0\0\0\0", "an MP4 or M4A file"),
        (
            b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\xf7\x81",
            "a WebM or Matroska file",
        ),
        (b"FORM\0\0\x10\0AIFFCOMM", "an AIFF file"),
        (b"RIFF\0\0\x10\0AVI LIST", "a RIFF file that is not WAV"),
    ] {
        let text = message(start);
        assert!(text.contains(what) && text.contains("ffmpeg"), "{text}");
    }
    assert_eq!(
        decode(&wav(1, 1, 44_100, 16, &[], false, None)).unwrap(),
        Vec::<i16>::new()
    );
}

#[test]
fn noise_never_panics() {
    let mut state = 0x1234_5678_9abc_def1u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let good = wav(
        1,
        2,
        22_050,
        16,
        &s16(&tone(22_050, 500.0, 0.05, 0.4)),
        true,
        None,
    );
    for _ in 0..3000 {
        let mut bytes = good.clone();
        for _ in 0..1 + next() % 6 {
            let at = (next() % 64.min(bytes.len() as u64)) as usize;
            bytes[at] = next() as u8;
        }
        bytes.truncate((next() % (bytes.len() as u64 + 1)) as usize);
        // A damaged header may also make it raw PCM, of any length.
        let mut out = Vec::new();
        if Audio::new(&bytes[..]).read_to_end(&mut out).is_ok() {
            assert!(out.len() <= bytes.len() * 16);
        }
    }
}

/// A caller asking for whole chunks gets whole chunks until the end, also
/// when the source trickles: the upload then has the same chunks as for a
/// plain file.
#[test]
fn reads_fill_the_buffer() {
    let raw: Vec<u8> = (0..20_001u32).map(|i| i as u8).collect();
    let file = wav(
        1,
        2,
        44_100,
        16,
        &s16(&tone(44_100, 300.0, 1.5, 0.3)),
        false,
        None,
    );
    for source in [&raw[..], &file[..]] {
        let mut audio = Audio::new(Trickle(source));
        let mut sizes = Vec::new();
        let mut buf = [0u8; 3200];
        loop {
            let n = audio.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            sizes.push(n);
        }
        assert!(sizes.len() > 4, "{sizes:?}");
        assert!(
            sizes[..sizes.len() - 1].iter().all(|&n| n == 3200),
            "{sizes:?}"
        );
    }
    // A file that turns bad midway: the good part first, then the error.
    let mut cut = wav(1, 1, RATE, 16, &[1, 0, 2, 0], false, None);
    cut.truncate(30);
    assert!(Audio::new(&cut[..]).read(&mut [0u8; 64]).is_err());
}

/// An MP3 file without a tag is known by two frames in a row; raw PCM that
/// merely starts with the same bytes is passed through whole.
#[test]
fn untagged_mp3_and_pcm_that_looks_like_one() {
    // MPEG-1 layer III, 128 kbit/s, 44.1 kHz: frames of 417 bytes.
    let mut mp3 = vec![0u8; 2000];
    for start in [0usize, 417, 834] {
        mp3[start..start + 4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    }
    let mut out = Vec::new();
    let error = Audio::new(&mp3[..]).read_to_end(&mut out).unwrap_err();
    assert!(error.to_string().contains("an MP3 file"), "{error}");

    // The same first bytes, no second frame: PCM (two samples of -1025
    // and 144), every byte of it, also when shorter than a frame and when
    // it trickles in.
    for len in [2usize, 4, 12, 13, 300, 417, 420, 421, 5000] {
        let mut pcm: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
        let head = [0xFF, 0xFB, 0x90, 0x00];
        let n = len.min(4);
        pcm[..n].copy_from_slice(&head[..n]);
        if len > 419 {
            pcm[417] = 0x00;
        }
        for trickle in [false, true] {
            let mut out = Vec::new();
            if trickle {
                Audio::new(Trickle(&pcm)).read_to_end(&mut out).unwrap();
            } else {
                Audio::new(&pcm[..]).read_to_end(&mut out).unwrap();
            }
            assert_eq!(out, pcm, "{len} bytes");
        }
    }
}
