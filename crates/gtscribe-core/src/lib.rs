//! Client for Google's paired `/down` + `/up` voice-search speech endpoints.
//!
//! Input is raw signed 16-bit little-endian, 16 kHz, mono PCM; [`Audio`]
//! turns a WAV file of any usual kind into that. See `docs/protocol.md`
//! for the byte-level specification.
//!
//! ```no_run
//! let pcm = std::fs::File::open("recording.pcm")?;
//! let result = gtscribe_core::recognize(pcm, true, &gtscribe_core::Options::default(), |text| {
//!     eprintln!("partial: {text}");
//! })?;
//! println!("{}", result.text);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod audio;
mod client;
mod control;
mod error;
mod http;
pub mod level;
#[cfg(feature = "mic")]
mod mic;
pub mod vad;
pub mod wire;

pub use audio::Audio;
pub use client::{
    build_request, json_string, new_request_id, preconnect, recognize, Capture, Channel, Options,
    StreamingSession, Transcript,
};
pub use control::CancelToken;
pub use error::{Error, Result};
pub use http::{Endpoint, Proxy, PRECONNECT_MAX_IDLE};
pub use level::Leveler;
#[cfg(feature = "mic")]
pub use mic::Microphone;
pub use vad::{Cue, Pause, PauseDetector, SilenceDetector};
pub use wire::{Alternative, Segment};
