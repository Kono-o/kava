//! # kava-core
//!
//! A faithful port of [cava](https://github.com/karlstav/cava)'s DSP core (`cavacore.c`):
//! band planning, windowed FFTs, equalization, gravity falloff, integral smoothing and
//! automatic sensitivity. With the default configuration the output matches the C code to
//! floating-point noise (verified by the `parity-tests` crate).
//!
//! The crate does no I/O. Feed it interleaved samples, get bar heights back:
//!
//! ```
//! use kava_core::{Analyzer, ChannelCount};
//!
//! let mut analyzer = Analyzer::new(44_100, ChannelCount::Stereo)?;
//! let chunk = vec![0.0_f32; 1024]; // interleaved L/R, normalized to -1.0..=1.0
//! let frame = analyzer.process(&chunk);
//! assert_eq!(frame.left().len(), 32);
//! assert!(frame.silent);
//! # Ok::<(), kava_core::Error>(())
//! ```
//!
//! [`filters`] holds cava's post-processing (monstercat, waves, mono mixing), which cava
//! applies outside the core.

mod analyzer;
mod config;
pub mod filters;
mod plan;

pub use analyzer::{Analyzer, Frame};
pub use config::{ChannelCount, Config};

/// Largest sample rate cava accepts.
pub const MAX_SAMPLE_RATE: u32 = 384_000;

/// Scale applied to normalized `f32` samples before analysis (cava's 16-bit path).
pub const SAMPLE_SCALE: f64 = 32_768.0;

/// Configuration errors. Messages mirror `cava_init`'s.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Error {
   /// Sample rate outside `1..=384000`.
   #[error("illegal sample rate {0} Hz (supported: 1..=384000)")]
   SampleRate(u32),
   /// Zero bars, or more than the FFT can resolve.
   #[error("illegal number of bars {bars} (must be 1..={max} at this sample rate)")]
   Bars {
      /// Requested bars.
      bars: usize,
      /// Maximum for the sample rate.
      max: usize,
   },
   /// A cutoff of zero.
   #[error("cutoff frequencies must be positive")]
   CutoffZero,
   /// `low >= high`.
   #[error("high cutoff ({high} Hz) must be higher than low cutoff ({low} Hz)")]
   CutoffOrder {
      /// Low cutoff.
      low: u32,
      /// High cutoff.
      high: u32,
   },
   /// High cutoff above Nyquist.
   #[error("high cutoff ({high} Hz) can't be higher than sample rate / 2 ({nyquist} Hz)")]
   Nyquist {
      /// High cutoff.
      high: u32,
      /// `rate / 2`.
      nyquist: u32,
   },
   /// A non-finite or negative tuning value.
   #[error("{name} must be a finite, non-negative number (got {value})")]
   Parameter {
      /// Parameter name.
      name: &'static str,
      /// Offending value.
      value: f64,
   },
}

/// Result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;
