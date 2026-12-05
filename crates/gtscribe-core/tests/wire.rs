//! Offline protocol tests: encoding vectors, decoding rules and limits.

use gtscribe_core::wire::*;
use gtscribe_core::Error;
use std::io::{self, Read};

const EXPECTED: &str =
    "and so my fellow Americans ask not what your country can do for you ask what you can do for your country";

fn fixture(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/");
    std::fs::read(format!("{path}{name}")).unwrap()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn vector(key: &str) -> String {
    let json = String::from_utf8(fixture("wire-vectors.json")).unwrap();
    let start = json.find(&format!("\"{key}\"")).unwrap();
    let rest = &json[start + key.len() + 2..];
    let rest = &rest[rest.find(':').unwrap() + 1..];
    let rest = rest.trim_start();
    if let Some(s) = rest.strip_prefix('"') {
        s[..s.find('"').unwrap()].to_owned()
    } else {
        rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap()].to_owned()
    }
}

fn blob(n: u64, b: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    put_blob(&mut v, n, b);
    v
}

fn integer(n: u64, x: u64) -> Vec<u8> {
    let mut v = Vec::new();
    put_integer(&mut v, n, x);
    v
}

fn event(fin: Option<&[u8]>, partial: Option<&str>, status: Option<u64>) -> Vec<u8> {
    let mut result = Vec::new();
    if let Some(f) = fin {
        result.extend(blob(3, &blob(3, &blob(1, f))));
    }
    if let Some(p) = partial {
        result.extend(blob(4, &blob(1, &blob(1, p.as_bytes()))));
    }
    let mut message = if result.is_empty() {
        Vec::new()
    } else {
        blob(1_253_625, &blob(1, &result))
    };
    if let Some(s) = status {
        message.extend(integer(1, s));
    }
    frame(&message).unwrap()
}

fn decode(data: &[u8]) -> gtscribe_core::Result<String> {
    read_results(&mut io::Cursor::new(data), &mut |_| Ok(()))
}

fn decode_partials(data: &[u8]) -> (gtscribe_core::Result<String>, Vec<String>) {
    let mut partials = Vec::new();
    let r = read_results(&mut io::Cursor::new(data), &mut |t| {
        partials.push(t.to_owned());
        Ok(())
    });
    (r, partials)
}

struct OneByte(io::Cursor<Vec<u8>>);
impl Read for OneByte {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(1);
        self.0.read(&mut buf[..n])
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

#[test]
fn header_matches_recovered_vector_exactly() {
    let id = vector("request_id");
    let h = header(&id);
    assert_eq!(h.len(), 225);
    assert_eq!(vector("header_length"), "225");
    assert_eq!(hex(&h), vector("header_hex"));
    assert_eq!(hex(&PREAMBLE), vector("preamble_hex"));
    let prefix = upload_prefix(&id);
    assert_eq!(hex(&prefix[..14]), "0000c548232af5c805ff000000e1");
}

#[test]
fn audio_and_end_frames_match_vectors() {
    assert_eq!(vector("pcm_hex"), "0080ff7f");
    assert_eq!(
        hex(&audio_frame(&[0x00, 0x80, 0xff, 0x7f]).unwrap()),
        vector("audio_frame_hex")
    );
    assert_eq!(hex(&END_FRAME), vector("end_frame_hex"));
    assert_eq!(audio_frame(&[0u8; CHUNK_BYTES]).unwrap().len(), 3215);
    // The reusing form gives the same bytes whatever the buffer held, for
    // every length around the points where a length prefix grows.
    let mut reused = vec![7u8; 9];
    for n in [
        2usize, 4, 120, 122, 124, 126, 128, 130, 3200, 16_376, 16_378, 16_380, 16_384, 40_000,
    ] {
        let pcm: Vec<u8> = (0..n).map(|i| i as u8).collect();
        let mut inner = Vec::new();
        put_blob(&mut inner, 1, &pcm);
        let mut msg = Vec::new();
        put_integer(&mut msg, 2, 1);
        put_blob(&mut msg, 293_101, &inner);
        audio_frame_into(&mut reused, &pcm).unwrap();
        assert_eq!(reused, frame(&msg).unwrap(), "{n} bytes");
    }
}

#[test]
fn bad_audio_chunks_rejected() {
    for chunk in [&b""[..], b"\0", b"abc"] {
        assert!(matches!(audio_frame(chunk), Err(Error::Protocol(_))));
    }
}

#[test]
fn real_captured_response() {
    let (r, partials) = decode_partials(&fixture("public-jfk-response.bin"));
    assert_eq!(r.unwrap(), EXPECTED);
    assert_eq!(partials.len(), 43);
    assert_eq!(partials[0], "and");
    assert_eq!(partials[4], "and so my fellow");
}

#[test]
fn one_byte_network_reads() {
    let mut src = OneByte(io::Cursor::new(fixture("public-jfk-response.bin")));
    assert_eq!(read_results(&mut src, &mut |_| Ok(())).unwrap(), EXPECTED);
}

#[test]
fn every_truncation_rejected() {
    let data = event(Some(b"hello"), None, Some(1));
    for cut in 0..data.len() {
        assert!(
            matches!(decode(&data[..cut]), Err(Error::Protocol(_))),
            "cut {cut}"
        );
    }
    assert_eq!(decode(&data).unwrap(), "hello");
}

#[test]
fn varint_roundtrip_boundaries_and_random() {
    let mut values = vec![
        0,
        1,
        127,
        128,
        255,
        16383,
        16384,
        1 << 32,
        1 << 63,
        u64::MAX,
    ];
    let mut rng = Rng(4810);
    values.extend((0..1000).map(|_| rng.next()));
    for v in values {
        let mut b = Vec::new();
        put_varint(&mut b, v);
        let mut off = 0;
        assert_eq!(read_varint(&b, &mut off).unwrap(), v);
        assert_eq!(off, b.len());
    }
}

#[test]
fn varint_overflow_and_truncation() {
    let mut ten = vec![0xffu8; 9];
    ten.push(0x02);
    for data in [vec![0x80u8], vec![0x80; 10], ten] {
        let mut off = 0;
        assert!(read_varint(&data, &mut off).is_err(), "{data:?}");
    }
}

#[test]
fn field_types_and_unknown_fields() {
    let mut data = integer(1, 42);
    data.extend(blob(2, b"hello"));
    data.push(0x19);
    data.extend([0u8; 8]);
    data.push(0x25);
    data.extend([0u8; 4]);
    let f = fields(&data).unwrap();
    let kinds: Vec<_> = f.iter().map(|x| (x.number, x.wire)).collect();
    assert_eq!(kinds, [(1, 0), (2, 2), (3, 1), (4, 5)]);
    let mut msg = blob(987_654, b"ignored");
    msg.extend(integer(1, 1));
    assert_eq!(decode(&frame(&msg).unwrap()).unwrap(), "");
}

#[test]
fn invalid_field_number_type_length_count() {
    let mut big = Vec::new();
    put_varint(&mut big, 536_870_912 << 3);
    big.push(0);
    let many: Vec<u8> = integer(1, 0).repeat(16_385);
    let cases: Vec<Vec<u8>> = vec![
        vec![0],
        vec![0x0b],
        vec![0x0a, 0xff, 0xff, 0x01],
        [vec![0x09], vec![0; 7]].concat(),
        [vec![0x0d], vec![0; 3]].concat(),
        big,
        many,
    ];
    for c in cases {
        assert!(fields(&c).is_err(), "{:?}", &c[..c.len().min(10)]);
    }
    assert_eq!(fields(&integer(1, 0).repeat(16_384)).unwrap().len(), 16_384);
}

#[test]
fn frame_size_limits() {
    for size in [MAX_FRAME as u32 + 1, u32::MAX] {
        assert!(decode(&size.to_be_bytes()).is_err());
    }
    assert!(frame(&vec![0; MAX_FRAME + 1]).is_err());
}

#[test]
fn empty_frames_and_flood_guard_reset() {
    let empty = frame(b"").unwrap();
    let mut data = empty.repeat(4096);
    data.extend(event(Some(b"one"), None, None));
    data.extend(empty.repeat(4096));
    data.extend(event(Some(b"two"), None, Some(1)));
    assert_eq!(decode(&data).unwrap(), "one two");
    let mut flood = empty.repeat(4097);
    flood.extend(event(None, None, Some(1)));
    assert!(decode(&flood).is_err());
}

#[test]
fn rejected_and_unknown_statuses() {
    for s in [2, 3] {
        assert!(matches!(
            decode(&event(None, None, Some(s))),
            Err(Error::Protocol(_))
        ));
    }
    let mut data = event(None, None, Some(999));
    data.extend(event(Some(b"later"), None, Some(1)));
    assert_eq!(decode(&data).unwrap(), "later");
}

#[test]
fn unicode_and_invalid_utf8() {
    let text = "café שלום ייִדיש 🙂";
    assert_eq!(
        decode(&event(Some(text.as_bytes()), None, Some(1))).unwrap(),
        text
    );
    assert!(decode(&event(Some(b"\xff"), None, Some(1))).is_err());
}

#[test]
fn partials_replace_and_finals_append() {
    let mut data = event(None, Some("hel"), None);
    data.extend(event(None, Some("hello"), None));
    data.extend(event(Some(b"hello"), Some("wor"), None));
    data.extend(event(Some(b"world"), None, Some(1)));
    let (r, p) = decode_partials(&data);
    assert_eq!(r.unwrap(), "hello world");
    assert_eq!(p, ["hel", "hello", "hello wor", "hello world"]);
}

#[test]
fn first_final_alternative_only() {
    let mut segment = blob(3, &blob(1, b"first"));
    segment.extend(blob(3, &blob(1, b"second")));
    let mut payload = blob(1_253_625, &blob(1, &blob(3, &segment)));
    payload.extend(integer(1, 1));
    assert_eq!(decode(&frame(&payload).unwrap()).unwrap(), "first");
}

#[test]
fn partial_tokens_concatenated() {
    let mut tokens = blob(1, &blob(1, b"hello"));
    tokens.extend(blob(1, &blob(1, b" world")));
    let mut data = frame(&blob(1_253_625, &blob(1, &blob(4, &tokens)))).unwrap();
    data.extend(event(None, None, Some(1)));
    let (r, p) = decode_partials(&data);
    assert_eq!(r.unwrap(), "");
    assert_eq!(p, ["hello world"]);
}

#[test]
fn raw_text_preserved() {
    for t in [
        "i has two apple",
        "hello comma world period",
        "Hello, world! How are you?",
        "john@example.com",
        "can't",
        "NASA",
        "12.50",
        "line one\nline two",
    ] {
        assert_eq!(
            decode(&event(Some(t.as_bytes()), None, Some(1))).unwrap(),
            t
        );
    }
}

#[test]
fn whitespace_final_and_partial_only_completion() {
    assert_eq!(decode(&event(Some(b" \t\n"), None, Some(1))).unwrap(), "");
    assert_eq!(decode(&event(None, Some("draft"), Some(1))).unwrap(), "");
}

#[test]
fn random_malformed_payloads_never_panic() {
    let mut rng = Rng(4810);
    for _ in 0..5000 {
        let n = (rng.next() % 256) as usize;
        let data = rng.bytes(n);
        let _ = fields(&data);
        let _ = decode(&frame(&data).unwrap());
    }
}

#[test]
fn callback_error_aborts_decoding() {
    let r = read_results(
        &mut io::Cursor::new(fixture("public-jfk-response.bin")),
        &mut |_| Err(Error::Cancelled),
    );
    assert!(matches!(r, Err(Error::Cancelled)));
}

#[test]
fn group_and_reserved_wire_types_rejected() {
    for wire in [3u8, 4, 6, 7] {
        let data = [(1 << 3) | wire, 0];
        assert!(
            matches!(fields(&data), Err(Error::Protocol(_))),
            "wire type {wire}"
        );
        assert!(decode(&frame(&data).unwrap()).is_err());
    }
}

#[test]
fn field_one_as_bytes_or_fixed_is_not_a_status() {
    // Field 1 with wire types 2, 1 and 5 must not complete or reject.
    let mut msg = blob(1, &[1]);
    msg.push(0x09);
    msg.extend(1u64.to_le_bytes());
    msg.push(0x0d);
    msg.extend(2u32.to_le_bytes());
    let mut data = frame(&msg).unwrap();
    assert!(
        decode(&data).is_err(),
        "must still be waiting for completion"
    );
    data.extend(event(Some(b"done"), None, Some(1)));
    assert_eq!(decode(&data).unwrap(), "done");
}

#[test]
fn first_status_field_wins() {
    let mut msg = integer(1, 999);
    msg.extend(integer(1, 1));
    let mut data = frame(&msg).unwrap();
    data.extend(event(Some(b"later"), None, Some(1)));
    assert_eq!(decode(&data).unwrap(), "later");
}

#[test]
fn several_events_and_recognitions_in_one_frame() {
    let ev = |fin: Option<&str>, partial: Option<&str>| {
        let mut r = Vec::new();
        if let Some(f) = fin {
            r.extend(blob(3, &blob(3, &blob(1, f.as_bytes()))));
        }
        if let Some(p) = partial {
            r.extend(blob(4, &blob(1, &blob(1, p.as_bytes()))));
        }
        blob(1, &r)
    };
    let mut rec1 = ev(None, Some("one"));
    rec1.extend(ev(Some("one"), Some("tw")));
    let mut two_segments = blob(3, &blob(3, &blob(1, b"two")));
    two_segments.extend(blob(3, &blob(3, &blob(1, b"three"))));
    let rec2 = blob(1, &two_segments);
    let mut msg = blob(1_253_625, &rec1);
    msg.extend(blob(1_253_625, &rec2));
    msg.extend(integer(1, 1));
    let (r, p) = decode_partials(&frame(&msg).unwrap());
    assert_eq!(r.unwrap(), "one two three");
    assert_eq!(p, ["one", "one tw", "one two three"]);
}

#[test]
fn data_after_completion_is_ignored() {
    let mut data = event(Some(b"done"), None, Some(1));
    data.extend(b"trailing garbage that is never read");
    assert_eq!(decode(&data).unwrap(), "done");
}

#[test]
fn mutated_real_response_never_panics() {
    let base = fixture("public-jfk-response.bin");
    let mut rng = Rng(0x5eed);
    let mut completed = 0u32;
    for _ in 0..100_000 {
        // Work on a window so each case is cheap but still real structure.
        let start = (rng.next() as usize) % (base.len() - 600);
        let mut data = base[start..start + 600].to_vec();
        for _ in 0..1 + rng.next() % 4 {
            let i = (rng.next() as usize) % data.len();
            match rng.next() % 4 {
                0 => data[i] = rng.next() as u8,
                1 => data[i] ^= 1 << (rng.next() % 8),
                2 => {
                    data.remove(i);
                }
                _ => data.insert(i, rng.next() as u8),
            }
        }
        if decode(&data).is_ok() {
            completed += 1;
        }
        let _ = fields(&data);
    }
    // Windows rarely contain the completion status; this only guards panics.
    let _ = completed;
    // Whole-file mutations as well.
    for _ in 0..2_000 {
        let mut data = base.clone();
        for _ in 0..1 + rng.next() % 6 {
            let i = (rng.next() as usize) % data.len();
            data[i] = rng.next() as u8;
        }
        let _ = decode(&data);
    }
}

#[test]
fn default_profile_is_the_recovered_configuration() {
    let id = vector("request_id");
    assert_eq!(header_for(&Profile::default(), &id), header(&id));
    assert_eq!(
        hex(&header_for(&Profile::parse("").unwrap(), &id)),
        vector("header_hex")
    );
    assert_eq!(
        Profile::parse("# nothing\n\n  \n").unwrap(),
        Profile::default()
    );
}

#[test]
fn profile_changes_only_what_it_names() {
    let id = vector("request_id");
    let p = Profile::parse(
        "locale = en_GB   # British English\nsettings = 3:5 5:1 7:0 13:0 20:1 21:1 22:1\n",
    )
    .unwrap();
    assert_eq!(p.locale, "en_GB");
    assert_eq!(p.settings.last(), Some(&(22, 1)));
    let custom_bytes = header_for(&p, &id);
    let default_bytes = header(&id);
    let h = fields(&custom_bytes).unwrap();
    let locale = fields(blobs(&fields(blobs(&h, 293_000)[0]).unwrap(), 2)[0]).unwrap();
    assert_eq!(locale[0].value, Value::Bytes(b"en_GB"));
    assert_eq!(fields(blobs(&h, 294_500)[0]).unwrap().len(), 7);
    // Everything else is byte-identical to the default.
    let d = fields(&default_bytes).unwrap();
    for n in [1u32, 2, 293_100, 294_000, 27_423_252, 77_499_489] {
        let a: Vec<_> = h
            .iter()
            .filter(|f| f.number == n)
            .map(|f| f.value)
            .collect();
        let b: Vec<_> = d
            .iter()
            .filter(|f| f.number == n)
            .map(|f| f.value)
            .collect();
        assert_eq!(a, b, "field {n}");
    }
    let custom = Profile::parse("up_path = /x/up\ndown_path=/x/down\nclient=a b\n").unwrap();
    assert_eq!(
        (
            custom.up_path.as_str(),
            custom.down_path.as_str(),
            custom.client.as_str()
        ),
        ("/x/up", "/x/down", "a b")
    );
}

#[test]
fn bad_profiles_rejected() {
    for bad in [
        "nonsense",
        "colour = blue",
        "settings = 3",
        "settings = 0:1",
        "settings = a:b",
        "up_path = no-slash",
        "down_path = /a?b=c",
        "up_path = /a b",
        "trailing_silence = -1",
        "trailing_silence = 31",
        "trailing_silence = soon",
    ] {
        assert!(Profile::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn profile_sets_trailing_silence() {
    use std::time::Duration;
    assert_eq!(Profile::default().trailing_silence, None);
    assert_eq!(
        Profile::parse("trailing_silence = 0")
            .unwrap()
            .trailing_silence,
        Some(Duration::ZERO)
    );
    assert_eq!(
        Profile::parse("trailing_silence = 1.5  # seconds")
            .unwrap()
            .trailing_silence,
        Some(Duration::from_millis(1500))
    );
}

#[test]
fn segments_carry_times_confidence_and_other_readings() {
    use gtscribe_core::wire::{read_results_into, ResultDecoder};
    let mut decoder = ResultDecoder::new();
    let text = read_results_into(
        &mut io::Cursor::new(fixture("public-jfk-response.bin")),
        &mut decoder,
        &mut |_| Ok(()),
    )
    .unwrap();
    let s = &decoder.segments;
    eprintln!(
        "{:?}",
        s.iter()
            .map(|s| (&s.text, s.start, s.end, s.confidence, s.alternatives.len()))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        s.iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        text
    );
    assert!(s.len() >= 2);
    for (i, seg) in s.iter().enumerate() {
        let (start, end) = (seg.start.unwrap(), seg.end.unwrap());
        assert!(start < end, "{seg:?}");
        if i > 0 {
            assert!(start >= s[i - 1].end.unwrap());
        }
        let c = seg.confidence.unwrap();
        assert!((0.5..=1.0).contains(&c), "{c}");
        assert!(
            !seg.alternatives.is_empty()
                && seg.alternatives.len() <= gtscribe_core::wire::MAX_ALTERNATIVES
        );
        assert!(seg
            .alternatives
            .iter()
            .all(|a| !a.text.is_empty() && a.text != seg.text));
    }
    // The recording is 11 s long.
    assert!(s.last().unwrap().end.unwrap() < std::time::Duration::from_secs(12));
}

fn fixed32(n: u64, bytes: [u8; 4]) -> Vec<u8> {
    let mut v = Vec::new();
    put_varint(&mut v, (n << 3) | 5);
    v.extend_from_slice(&bytes);
    v
}

#[test]
fn segment_extras_are_optional_and_never_an_error() {
    use gtscribe_core::wire::{read_results_into, ResultDecoder, Segment};
    use std::time::Duration;
    let reading = |text: &str, extra: Vec<u8>| {
        let mut r = blob(1, text.as_bytes());
        r.extend(extra);
        blob(3, &r)
    };
    // A segment with everything, one with nothing but text, one whose
    // extras have the wrong types, and one with far too many readings.
    let mut full = integer(1, 170_000);
    full.extend(integer(2, 2_690_000));
    full.extend(reading(" hello there", fixed32(2, 0.9f32.to_le_bytes())));
    full.extend(reading("hello their", fixed32(2, 0.4f32.to_le_bytes())));
    full.extend(reading("  ", Vec::new()));
    let bare = reading("general", Vec::new());
    let mut odd = blob(1, b"start as bytes");
    odd.extend(fixed32(2, [0, 0, 0xc0, 0x7f]));
    odd.extend(reading("kenobi", integer(2, 7)));
    let mut many = reading("x", Vec::new());
    for i in 0..40 {
        many.extend(reading(&format!("y{i}"), Vec::new()));
    }
    let mut result = Vec::new();
    for segment in [full, bare, odd, many] {
        result.extend(blob(3, &segment));
    }
    let mut message = blob(1_253_625, &blob(1, &result));
    message.extend(integer(1, 1));
    let mut decoder = ResultDecoder::new();
    let text = read_results_into(
        &mut io::Cursor::new(frame(&message).unwrap()),
        &mut decoder,
        &mut |_| Ok(()),
    )
    .unwrap();
    assert_eq!(text, "hello there general kenobi x");
    let s = &decoder.segments;
    assert_eq!(s.len(), 4);
    assert_eq!(
        (s[0].start, s[0].end, s[0].confidence),
        (
            Some(Duration::from_micros(170_000)),
            Some(Duration::from_micros(2_690_000)),
            Some(0.9)
        )
    );
    assert_eq!(s[0].alternatives.len(), 1);
    assert_eq!(
        (
            s[0].alternatives[0].text.as_str(),
            s[0].alternatives[0].confidence
        ),
        ("hello their", Some(0.4))
    );
    assert_eq!(
        s[1],
        Segment {
            text: "general".into(),
            ..Segment::default()
        }
    );
    assert_eq!((s[2].start, s[2].end, s[2].confidence), (None, None, None));
    assert_eq!(
        s[3].alternatives.len(),
        gtscribe_core::wire::MAX_ALTERNATIVES
    );
}

#[test]
fn pauses_and_confidence_come_from_the_segments() {
    use gtscribe_core::wire::Segment;
    use gtscribe_core::{Channel, Transcript};
    use std::time::Duration;
    let seg = |text: &str, start: u64, end: u64, c: f32| Segment {
        text: text.into(),
        start: Some(Duration::from_millis(start)),
        end: Some(Duration::from_millis(end)),
        confidence: Some(c),
        alternatives: Vec::new(),
    };
    let t = Transcript {
        text: "and so my fellow americans ask not what".into(),
        channel: Channel::Down,
        profile: 0,
        segments: vec![
            seg("and so my fellow americans", 170, 2690, 0.9),
            seg("ask not", 3150, 4890, 0.6),
            seg("what", 5300, 6000, 0.3),
        ],
    };
    let p = t.pauses();
    assert_eq!(p.len(), 8);
    assert!(
        (p[4] - 0.46).abs() < 1e-3 && (p[6] - 0.41).abs() < 1e-3,
        "{p:?}"
    );
    assert!(p
        .iter()
        .enumerate()
        .all(|(i, &v)| v == 0.0 || i == 4 || i == 6));
    assert!((t.confidence().unwrap() - (0.9 * 5.0 + 0.6 * 2.0 + 0.3) / 8.0).abs() < 1e-5);
    let plain = Transcript {
        text: "x".into(),
        channel: Channel::Up,
        profile: 0,
        segments: Vec::new(),
    };
    assert!(plain.pauses().is_empty() && plain.confidence().is_none());
    // Segments without times give no pauses.
    let untimed = Transcript {
        segments: vec![
            Segment {
                text: "a b".into(),
                ..Segment::default()
            },
            Segment {
                text: "c".into(),
                ..Segment::default()
            },
        ],
        ..plain
    };
    assert_eq!(untimed.pauses(), [0.0, 0.0, 0.0]);
}

#[test]
fn result_as_json() {
    use gtscribe_core::wire::{Alternative, Segment};
    use gtscribe_core::{json_string, Channel, Transcript};
    use std::time::Duration;
    assert_eq!(
        json_string("a \"b\" \\ \n\t\u{1} é"),
        "\"a \\\"b\\\" \\\\ \\n\\t\\u0001 é\""
    );
    let t = Transcript {
        text: "hello \"there\"".into(),
        channel: Channel::Down,
        profile: 0,
        segments: vec![
            Segment {
                text: "hello \"there\"".into(),
                start: Some(Duration::from_millis(170)),
                end: Some(Duration::from_millis(2690)),
                confidence: Some(0.5),
                alternatives: vec![Alternative {
                    text: "hallo".into(),
                    confidence: None,
                }],
            },
            Segment {
                text: "x".into(),
                ..Segment::default()
            },
        ],
    };
    assert_eq!(
        t.to_json(),
        "{\"text\": \"hello \\\"there\\\"\", \"confidence\": 0.500, \"channel\": \"down\", \"segments\": [\
         {\"start_s\": 0.17, \"end_s\": 2.69, \"confidence\": 0.500, \"text\": \"hello \\\"there\\\"\", \"alternatives\": [{\"text\": \"hallo\", \"confidence\": null}]}, \
         {\"start_s\": null, \"end_s\": null, \"confidence\": null, \"text\": \"x\", \"alternatives\": []}]}"
    );
    let empty = Transcript {
        text: String::new(),
        channel: Channel::Up,
        profile: 0,
        segments: Vec::new(),
    };
    assert_eq!(
        empty.to_json(),
        "{\"text\": \"\", \"confidence\": null, \"channel\": \"up\", \"segments\": []}"
    );
}

#[test]
fn settled_word_count_accompanies_each_partial() {
    use gtscribe_core::wire::{read_results_into, ResultDecoder};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let shared = Arc::new(AtomicUsize::new(usize::MAX));
    let mut decoder = ResultDecoder::new();
    decoder.settled_words = Some(shared.clone());
    let mut seen: Vec<(usize, usize, String)> = Vec::new();
    read_results_into(
        &mut io::Cursor::new(fixture("public-jfk-response.bin")),
        &mut decoder,
        &mut |text| {
            seen.push((
                shared.load(Ordering::SeqCst),
                text.split_whitespace().count(),
                text.to_owned(),
            ));
            Ok(())
        },
    )
    .unwrap();
    for (settled, words, text) in seen.iter().step_by(6) {
        eprintln!("{settled:2} of {words:2}: {text}");
    }
    assert!(seen.len() > 10);
    // Never more than the words shown; some partials have an open tail and
    // some a settled start; committed segments stay settled.
    assert!(seen.iter().all(|(settled, words, _)| settled <= words));
    assert!(seen.iter().any(|(settled, words, _)| settled < words));
    assert!(seen.iter().any(|(settled, _, _)| *settled > 0));
    let last = seen.last().unwrap();
    assert!(
        last.0 >= 7,
        "the first two segments (7 words) are committed by the end: {last:?}"
    );

    // A draft without stability marks is all open; committed words are settled.
    let mut result = blob(3, &blob(3, &blob(1, b"hello there")));
    result.extend(blob(4, &blob(1, &blob(1, b" general kenobi"))));
    let message = blob(1_253_625, &blob(1, &result));
    let mut decoder = ResultDecoder::new();
    decoder.settled_words = Some(shared.clone());
    let mut got = Vec::new();
    decoder
        .feed(&message, &mut |t| {
            got.push((shared.load(Ordering::SeqCst), t.to_owned()));
            Ok(())
        })
        .unwrap();
    assert_eq!(got, [(2, "hello there general kenobi".to_owned())]);

    // Marked tokens: settled ones count until the first open one.
    let token = |text: &str, stability: f64| {
        let mut t = blob(1, text.as_bytes());
        put_varint(&mut t, (2 << 3) | 1);
        t.extend_from_slice(&stability.to_le_bytes());
        blob(1, &t)
    };
    let mut block = token("and so", 0.9);
    block.extend(token(" my fellow", 0.9));
    block.extend(token(" amer", 0.01));
    block.extend(token(" icans", 0.9));
    let message = blob(1_253_625, &blob(1, &blob(4, &block)));
    let mut decoder = ResultDecoder::new();
    decoder.settled_words = Some(shared.clone());
    let mut got = Vec::new();
    decoder
        .feed(&message, &mut |t| {
            got.push((shared.load(Ordering::SeqCst), t.to_owned()));
            Ok(())
        })
        .unwrap();
    assert_eq!(got, [(4, "and so my fellow amer icans".to_owned())]);
}

/// Whatever the service (or something on the path) sends, decoding ends in
/// a result or an error, never a panic or a runaway allocation: the real
/// response with bytes changed, cut short and spliced, and plain noise,
/// 20,000 variations from a fixed seed.
#[test]
fn damaged_responses_never_panic() {
    use gtscribe_core::wire::{read_results_into, ResultDecoder};
    let base = fixture("public-jfk-response.bin");
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (mut ok, mut failed) = (0, 0);
    for round in 0..20_000 {
        let mut data = base.clone();
        match round % 5 {
            // A few bytes changed.
            0 => {
                for _ in 0..1 + next() % 8 {
                    let at = (next() % data.len() as u64) as usize;
                    data[at] = next() as u8;
                }
            }
            // Cut short.
            1 => data.truncate((next() % data.len() as u64) as usize),
            // A piece removed.
            2 => {
                let from = (next() % data.len() as u64) as usize;
                let to = (from + (next() % 64) as usize).min(data.len());
                data.drain(from..to);
            }
            // A piece repeated somewhere else.
            3 => {
                let from = (next() % data.len() as u64) as usize;
                let to = (from + (next() % 200) as usize).min(data.len());
                let piece = data[from..to].to_vec();
                let at = (next() % data.len() as u64) as usize;
                data.splice(at..at, piece);
            }
            // Noise.
            _ => {
                data.truncate((next() % 400) as usize);
                data.iter_mut().for_each(|b| *b = next() as u8);
            }
        }
        let mut decoder = ResultDecoder::new();
        let mut partials = 0usize;
        match read_results_into(&mut io::Cursor::new(&data), &mut decoder, &mut |_| {
            partials += 1;
            Ok(())
        }) {
            Ok(text) => {
                ok += 1;
                assert!(
                    text.len() <= data.len() * 4 + 64,
                    "round {round}: text longer than its response"
                );
            }
            Err(_) => failed += 1,
        }
        assert!(partials <= data.len(), "round {round}");
        assert!(decoder.segments.len() <= data.len(), "round {round}");
    }
    eprintln!("{ok} decoded, {failed} refused");
    assert!(ok > 0 && failed > 0);
}
