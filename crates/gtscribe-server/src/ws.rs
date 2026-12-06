//! Minimal RFC 6455 WebSocket: handshake hash and frame codec.

use std::io::{self, Read, Write};

/// Largest message accepted from a client (1 MiB is about 32 s of audio).
pub const MAX_MESSAGE: usize = 1 << 20;

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in input.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The `Sec-WebSocket-Accept` value for a client key.
pub fn accept_key(key: &str) -> String {
    base64(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Read one complete message, answering pings and reassembling fragments.
/// `client_frames` is true on the server side, where frames must be masked.
/// A message larger than [`MAX_MESSAGE`] is an error.
pub fn read_message<S: Read + Write>(stream: &mut S, client_frames: bool) -> io::Result<Message> {
    read_message_up_to(stream, client_frames, MAX_MESSAGE)
}

/// As [`read_message`], with a size limit of the caller's (a trusted peer,
/// such as a browser's debugging port, can send messages of many megabytes).
pub fn read_message_up_to<S: Read + Write>(
    stream: &mut S,
    client_frames: bool,
    max: usize,
) -> io::Result<Message> {
    let mut data: Vec<u8> = Vec::new();
    let mut kind: Option<u8> = None;
    loop {
        let mut head = [0u8; 2];
        stream.read_exact(&mut head)?;
        let fin = head[0] & 0x80 != 0;
        if head[0] & 0x70 != 0 {
            return Err(bad("reserved bits set"));
        }
        let opcode = head[0] & 0x0f;
        let masked = head[1] & 0x80 != 0;
        if masked != client_frames {
            return Err(bad("wrong masking for this direction"));
        }
        let mut len = u64::from(head[1] & 0x7f);
        if len == 126 {
            let mut b = [0u8; 2];
            stream.read_exact(&mut b)?;
            len = u64::from(u16::from_be_bytes(b));
        } else if len == 127 {
            let mut b = [0u8; 8];
            stream.read_exact(&mut b)?;
            len = u64::from_be_bytes(b);
        }
        // Compared as 64-bit numbers: a length past 4 GiB must not wrap
        // around on a 32-bit machine.
        if len > max as u64 || data.len() as u64 + len > max as u64 {
            return Err(bad("message too large"));
        }
        let mut mask = [0u8; 4];
        if masked {
            stream.read_exact(&mut mask)?;
        }
        let mut payload = vec![0u8; len as usize];
        stream.read_exact(&mut payload)?;
        if masked {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        match opcode {
            0x8 => return Ok(Message::Close),
            0x9 => {
                if !fin || payload.len() > 125 {
                    return Err(bad("invalid ping"));
                }
                write_frame(stream, 0xA, &payload, !client_frames)?;
            }
            0xA => {}
            0x1 | 0x2 if kind.is_none() => {
                kind = Some(opcode);
                data = payload;
            }
            0x0 if kind.is_some() => data.extend_from_slice(&payload),
            _ => return Err(bad("unexpected frame")),
        }
        if fin && opcode <= 0x2 {
            return match kind {
                Some(0x1) => String::from_utf8(data)
                    .map(Message::Text)
                    .map_err(|_| bad("text is not UTF-8")),
                Some(_) => Ok(Message::Binary(data)),
                None => Err(bad("continuation without a start")),
            };
        }
    }
}

/// Write one unfragmented frame. `mask` must be true for client-to-server.
pub fn write_frame<W: Write>(
    stream: &mut W,
    opcode: u8,
    payload: &[u8],
    mask: bool,
) -> io::Result<()> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    let m = if mask { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(m | n as u8),
        n if n <= 0xffff => {
            out.push(m | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(m | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    if mask {
        // A fixed key is fine for tests and tools; browsers pick their own.
        let key = [0x37, 0xfa, 0x21, 0x3d];
        out.extend_from_slice(&key);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
    } else {
        out.extend_from_slice(payload);
    }
    stream.write_all(&out)?;
    stream.flush()
}

pub fn write_text<W: Write>(stream: &mut W, text: &str, mask: bool) -> io::Result<()> {
    write_frame(stream, 0x1, text.as_bytes(), mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_and_accept_key_known_answers() {
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(&sha1(&[b'a'; 1000])),
            "291e9a6c66994949b57ba5e650361e98fc36b1ba"
        );
        // The example from RFC 6455 section 1.3.
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    struct Pipe(io::Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Pipe {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Pipe {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.1.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn frames_round_trip_at_every_length_class() {
        for len in [0usize, 1, 125, 126, 127, 65_535, 65_536, 100_000] {
            let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let mut wire = Vec::new();
            write_frame(&mut wire, 0x2, &payload, true).unwrap();
            let mut p = Pipe(io::Cursor::new(wire), Vec::new());
            assert_eq!(
                read_message(&mut p, true).unwrap(),
                Message::Binary(payload)
            );
        }
    }

    #[test]
    fn fragments_pings_and_errors() {
        let mut wire = Vec::new();
        // "he" + ping + "llo" as a fragmented text message.
        wire.extend([0x01, 0x82, 0, 0, 0, 0, b'h', b'e']);
        wire.extend([0x89, 0x81, 0, 0, 0, 0, b'p']);
        wire.extend([0x80, 0x83, 0, 0, 0, 0, b'l', b'l', b'o']);
        let mut p = Pipe(io::Cursor::new(wire), Vec::new());
        assert_eq!(
            read_message(&mut p, true).unwrap(),
            Message::Text("hello".into())
        );
        assert_eq!(p.1, [0x8A, 0x01, b'p'], "ping must be answered with a pong");

        let unmasked = [0x82, 0x01, 0x00];
        assert!(read_message(
            &mut Pipe(io::Cursor::new(unmasked.to_vec()), Vec::new()),
            true
        )
        .is_err());
        let huge = [0x82, 0xff, 0, 0, 0, 0, 0x10, 0, 0, 0];
        assert!(read_message(&mut Pipe(io::Cursor::new(huge.to_vec()), Vec::new()), true).is_err());
        let stray = [0x80, 0x80, 0, 0, 0, 0];
        assert!(
            read_message(&mut Pipe(io::Cursor::new(stray.to_vec()), Vec::new()), true).is_err()
        );
        let bad_text = [0x81, 0x81, 0, 0, 0, 0, 0xff];
        assert!(read_message(
            &mut Pipe(io::Cursor::new(bad_text.to_vec()), Vec::new()),
            true
        )
        .is_err());
        let close = [0x88, 0x80, 0, 0, 0, 0];
        assert_eq!(
            read_message(&mut Pipe(io::Cursor::new(close.to_vec()), Vec::new()), true).unwrap(),
            Message::Close
        );
        assert!(read_message(&mut Pipe(io::Cursor::new(vec![0x82]), Vec::new()), true).is_err());
    }

    #[test]
    fn noise_and_absurd_lengths_never_panic() {
        // A 64-bit length that would wrap to something small in 32 bits.
        let mut huge = vec![0x82, 0x80 | 127];
        huge.extend_from_slice(&((1u64 << 32) + 5).to_be_bytes());
        huge.extend_from_slice(&[0u8; 32]);
        let mut pipe = Pipe(io::Cursor::new(huge), Vec::new());
        assert!(read_message(&mut pipe, true).is_err());

        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let (mut messages, mut errors) = (0, 0);
        for _ in 0..50_000 {
            let mut bytes: Vec<u8> = (0..next() % 300).map(|_| next() as u8).collect();
            // Half of the time start as a plausible masked data frame.
            if next() % 2 == 0 && bytes.len() > 2 {
                bytes[0] = 0x80 | (next() % 3) as u8;
                bytes[1] = 0x80 | (next() % 126) as u8;
            }
            let mut pipe = Pipe(io::Cursor::new(bytes), Vec::new());
            for _ in 0..8 {
                match read_message(&mut pipe, true) {
                    Ok(Message::Binary(b)) => {
                        assert!(b.len() <= MAX_MESSAGE);
                        messages += 1;
                    }
                    Ok(Message::Text(t)) => {
                        assert!(t.len() <= MAX_MESSAGE);
                        messages += 1;
                    }
                    Ok(Message::Close) => break,
                    Err(_) => {
                        errors += 1;
                        break;
                    }
                }
            }
        }
        assert!(
            messages > 0 && errors > 0,
            "{messages} messages, {errors} errors"
        );
    }
}
