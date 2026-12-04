//! Client for Google's paired `/down` + `/up` voice-search speech endpoints.
//!
//! Input is raw signed 16-bit little-endian, 16 kHz, mono PCM. See
//! `docs/protocol.md` for the byte-level specification.

mod error;
pub mod wire;

pub use error::{Error, Result};
