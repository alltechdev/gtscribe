//! The default microphone as a reader of the PCM the service takes.

use crate::Audio;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::io::{self, Read};
use std::sync::mpsc::{channel, Receiver, Sender};

/// Live audio from the system's default input device, in whatever format
/// it records, read as a WAV stream (32-bit float at the device's own rate
/// and channels). Open it with [`Microphone::open`], which wraps it in an
/// [`Audio`] so that reads give 16 kHz mono 16-bit PCM: hand that to
/// [`recognize`](crate::recognize) or copy it into a
/// [`StreamingSession`](crate::StreamingSession). Recording stops when it
/// is dropped.
pub struct Microphone {
    samples: Receiver<Vec<f32>>,
    buf: Vec<u8>,
    pos: usize,
    /// Dropped with the microphone: the recording thread then stops.
    _stop: Sender<()>,
}

fn failed(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("microphone: {e}"))
}

/// Start recording on the default input device, sending each buffer as
/// float samples; returns the device's rate and channel count. The stream
/// lives on this thread (it cannot move between threads on every
/// platform) until `stop` is dropped.
fn record(tx: Sender<Vec<f32>>, stop: Receiver<()>, ready: Sender<io::Result<(u32, u16)>>) {
    let start = || -> io::Result<(cpal::Stream, u32, u16)> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no microphone"))?;
        let config = device.default_input_config().map_err(failed)?;
        macro_rules! stream {
            ($t:ty, $f:expr) => {{
                let tx = tx.clone();
                device.build_input_stream(
                    config.config(),
                    move |data: &[$t], _: &_| {
                        let _ = tx.send(data.iter().map($f).collect());
                    },
                    |_| {},
                    None,
                )
            }};
        }
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => stream!(f32, |&s| s),
            cpal::SampleFormat::I16 => stream!(i16, |&s| f32::from(s) / 32768.0),
            cpal::SampleFormat::U16 => stream!(u16, |&s| (f32::from(s) - 32768.0) / 32768.0),
            cpal::SampleFormat::I32 => stream!(i32, |&s| s as f32 / 2_147_483_648.0),
            other => return Err(failed(format!("unsupported sample format {other}"))),
        }
        .map_err(failed)?;
        stream.play().map_err(failed)?;
        Ok((stream, config.sample_rate(), config.channels()))
    };
    match start() {
        Ok((stream, rate, channels)) => {
            let _ = ready.send(Ok((rate, channels)));
            let _ = stop.recv();
            drop(stream);
        }
        Err(e) => {
            let _ = ready.send(Err(e));
        }
    }
}

impl Microphone {
    pub fn open() -> io::Result<Audio<Microphone>> {
        let (tx, samples) = channel();
        let (stop_tx, stop) = channel();
        let (ready_tx, ready) = channel();
        std::thread::Builder::new()
            .name("gtscribe-microphone".into())
            .spawn(move || record(tx, stop, ready_tx))?;
        let (rate, channels) = ready
            .recv()
            .map_err(|_| failed("recording thread ended"))??;
        let mut header = Vec::with_capacity(44);
        header.extend_from_slice(b"RIFF\xff\xff\xff\xffWAVEfmt ");
        header.extend_from_slice(&16u32.to_le_bytes());
        header.extend_from_slice(&3u16.to_le_bytes());
        header.extend_from_slice(&channels.to_le_bytes());
        header.extend_from_slice(&rate.to_le_bytes());
        header.extend_from_slice(&(rate * u32::from(channels) * 4).to_le_bytes());
        header.extend_from_slice(&(channels * 4).to_le_bytes());
        header.extend_from_slice(&32u16.to_le_bytes());
        header.extend_from_slice(b"data\xff\xff\xff\xff");
        Ok(Audio::new(Microphone {
            samples,
            buf: header,
            pos: 0,
            _stop: stop_tx,
        }))
    }
}

impl Read for Microphone {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.buf.len() {
            let Ok(samples) = self.samples.recv() else {
                return Ok(0);
            };
            self.buf = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            self.pos = 0;
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}
