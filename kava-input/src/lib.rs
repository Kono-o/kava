//! # kava-input
//!
//! Audio capture for kava. Every backend yields interleaved `f32` samples normalized to
//! `-1.0..=1.0` and never blocks for longer than [`READ_TIMEOUT`], so the thread reading it
//! can always stop promptly.
//!
//! ```no_run
//! use kava_input::{SourceConfig, open};
//!
//! let mut source = open(&SourceConfig::default())?; // auto-detects a backend
//! let mut buf = vec![0.0; 1024];
//! let n = source.read(&mut buf)?;
//! println!("{}: {n} samples", source.description());
//! # Ok::<(), kava_input::SourceError>(())
//! ```

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

pub use kava_core::ChannelCount;

#[cfg(feature = "alsa")]
mod alsa_source;
#[cfg(feature = "fifo")]
mod fifo_source;
#[cfg(feature = "jack")]
mod jack_source;
#[cfg(feature = "pulse")]
mod pulse_source;
mod synthetic;

#[cfg(feature = "alsa")]
pub use alsa_source::AlsaSource;
#[cfg(feature = "fifo")]
pub use fifo_source::FifoSource;
#[cfg(feature = "jack")]
pub use jack_source::JackSource;
#[cfg(feature = "pulse")]
pub use pulse_source::PulseSource;
pub use synthetic::SyntheticSource;

/// Longest a [`AudioSource::read`] call may block.
pub const READ_TIMEOUT: Duration = Duration::from_millis(100);

/// A running capture stream. Opening starts it; dropping stops it.
pub trait AudioSource: Send {
   /// Read interleaved normalized samples into `buf` (whole frames only). Returns the number
   /// of samples written, `0` if nothing arrived within [`READ_TIMEOUT`].
   fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError>;

   /// Sample rate the stream actually runs at.
   fn sample_rate(&self) -> u32;

   /// Channel layout the stream actually delivers.
   fn channels(&self) -> ChannelCount;

   /// Human-readable backend and device.
   fn description(&self) -> &str;

   /// Which backend this is.
   fn backend(&self) -> Backend;
}

/// Capture errors.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
   /// The backend was not compiled in.
   #[error("the {0} backend is not compiled into this build")]
   NotCompiled(Backend),
   /// No backend could be opened.
   #[error("no audio backend available ({0})")]
   NoBackend(String),
   /// Opening the device/stream failed.
   #[error("{backend}: {message}")]
   Open {
      /// Backend.
      backend: Backend,
      /// What went wrong.
      message: String,
   },
   /// The stream failed while running.
   #[error("{backend} stream: {message}")]
   Stream {
      /// Backend.
      backend: Backend,
      /// What went wrong.
      message: String,
   },
}

#[cfg_attr(not(any(feature = "pulse", feature = "alsa", feature = "jack", feature = "fifo")), allow(dead_code))]
impl SourceError {
   pub(crate) fn open(backend: Backend, message: impl fmt::Display) -> Self {
      Self::Open { backend, message: message.to_string() }
   }

   pub(crate) fn stream(backend: Backend, message: impl fmt::Display) -> Self {
      Self::Stream { backend, message: message.to_string() }
   }
}

/// Capture backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Backend {
   /// First of PulseAudio, JACK, ALSA loopback that opens.
   #[default]
   Auto,
   /// PulseAudio (or PipeWire via pipewire-pulse). Defaults to the monitor of the default
   /// output, i.e. what is playing.
   Pulse,
   /// ALSA capture device (output capture needs `snd-aloop`; default `hw:Loopback,1`).
   Alsa,
   /// JACK client, auto-connected to the system's capture/monitor ports.
   Jack,
   /// Named pipe of raw samples (default `/tmp/mpd.fifo`).
   Fifo,
   /// Built-in generated audio, for demos and tests.
   Synthetic,
}

impl Backend {
   /// Every variant.
   pub const ALL: [Backend; 6] = [Self::Auto, Self::Pulse, Self::Alsa, Self::Jack, Self::Fifo, Self::Synthetic];

   /// Lowercase name, as accepted by [`FromStr`].
   pub const fn name(self) -> &'static str {
      match self {
         Self::Auto => "auto",
         Self::Pulse => "pulse",
         Self::Alsa => "alsa",
         Self::Jack => "jack",
         Self::Fifo => "fifo",
         Self::Synthetic => "synthetic",
      }
   }

   /// Whether this build includes the backend.
   pub const fn is_compiled(self) -> bool {
      match self {
         Self::Auto | Self::Synthetic => true,
         Self::Pulse => cfg!(feature = "pulse"),
         Self::Alsa => cfg!(feature = "alsa"),
         Self::Jack => cfg!(feature = "jack"),
         Self::Fifo => cfg!(feature = "fifo"),
      }
   }
}

impl fmt::Display for Backend {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.write_str(self.name())
   }
}

impl FromStr for Backend {
   type Err = String;

   fn from_str(s: &str) -> Result<Self, String> {
      let s = s.trim().to_ascii_lowercase();
      let alias = match s.as_str() {
         "pipewire" | "pulseaudio" => "pulse",
         "test" | "demo" => "synthetic",
         other => other,
      };
      Self::ALL.into_iter().find(|b| b.name() == alias).ok_or_else(|| {
         format!("unknown backend `{s}` (expected one of: {})", Self::ALL.map(Backend::name).join(", "))
      })
   }
}

/// Raw sample encoding, for the FIFO backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SampleFormat {
   /// Signed 16-bit little endian (mpd's default).
   #[default]
   S16,
   /// Signed 32-bit little endian.
   S32,
   /// 32-bit float little endian.
   F32,
}

impl SampleFormat {
   /// Bytes per sample.
   pub const fn bytes(self) -> usize {
      match self {
         Self::S16 => 2,
         Self::S32 | Self::F32 => 4,
      }
   }

   /// Decode little-endian bytes into normalized samples; returns samples written.
   pub fn decode(self, bytes: &[u8], out: &mut [f32]) -> usize {
      let n = (bytes.len() / self.bytes()).min(out.len());
      let chunks = bytes.chunks_exact(self.bytes()).take(n);
      for (o, c) in out.iter_mut().zip(chunks) {
         *o = match self {
            Self::S16 => i16::from_le_bytes([c[0], c[1]]) as f32 / 32_768.0,
            Self::S32 => (i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64 / 2_147_483_648.0) as f32,
            Self::F32 => f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
         };
      }
      n
   }
}

impl FromStr for SampleFormat {
   type Err = String;

   fn from_str(s: &str) -> Result<Self, String> {
      match s.trim().to_ascii_lowercase().as_str() {
         "s16" | "s16le" | "16" => Ok(Self::S16),
         "s32" | "s32le" | "32" => Ok(Self::S32),
         "f32" | "f32le" | "float" => Ok(Self::F32),
         other => Err(format!("unknown sample format `{other}` (expected s16, s32 or f32)")),
      }
   }
}

/// What to open.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceConfig {
   /// Backend.
   pub backend: Backend,
   /// Device/source name; `None` picks the backend's default.
   pub device: Option<String>,
   /// Requested sample rate (backends may negotiate another; check the source).
   pub sample_rate: u32,
   /// Requested channels.
   pub channels: ChannelCount,
   /// Sample encoding of the FIFO.
   pub fifo_format: SampleFormat,
}

impl Default for SourceConfig {
   fn default() -> Self {
      Self {
         backend: Backend::Auto,
         device: None,
         sample_rate: 44_100,
         channels: ChannelCount::Stereo,
         fifo_format: SampleFormat::S16,
      }
   }
}

/// Open a capture stream. [`Backend::Auto`] tries PulseAudio, JACK, then the ALSA loopback.
pub fn open(cfg: &SourceConfig) -> Result<Box<dyn AudioSource>, SourceError> {
   match cfg.backend {
      Backend::Auto => {
         let mut tried = Vec::new();
         for backend in [Backend::Pulse, Backend::Jack, Backend::Alsa] {
            if !backend.is_compiled() {
               continue;
            }
            match open(&SourceConfig { backend, ..cfg.clone() }) {
               Ok(s) => return Ok(s),
               Err(e) => tried.push(e.to_string()),
            }
         }
         if tried.is_empty() {
            tried.push("no capture backend compiled in".into());
         }
         Err(SourceError::NoBackend(tried.join("; ")))
      }
      Backend::Synthetic => Ok(Box::new(SyntheticSource::new(cfg.sample_rate, cfg.channels))),
      #[cfg(feature = "pulse")]
      Backend::Pulse => Ok(Box::new(PulseSource::open(cfg.device.as_deref(), cfg.sample_rate, cfg.channels)?)),
      #[cfg(feature = "alsa")]
      Backend::Alsa => Ok(Box::new(AlsaSource::open(
         cfg.device.as_deref().unwrap_or(AlsaSource::DEFAULT_DEVICE),
         cfg.sample_rate,
         cfg.channels,
      )?)),
      #[cfg(feature = "jack")]
      Backend::Jack => Ok(Box::new(JackSource::open(cfg.device.as_deref(), cfg.channels)?)),
      #[cfg(feature = "fifo")]
      Backend::Fifo => Ok(Box::new(FifoSource::open(
         cfg.device.as_deref().unwrap_or(FifoSource::DEFAULT_PATH),
         cfg.sample_rate,
         cfg.channels,
         cfg.fifo_format,
      )?)),
      #[allow(unreachable_patterns)]
      other => Err(SourceError::NotCompiled(other)),
   }
}

/// The backend [`Backend::Auto`] would pick right now, if any.
pub fn detect() -> Option<Backend> {
   open(&SourceConfig::default()).ok().map(|s| s.backend())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn parse_backends() {
      assert_eq!("PipeWire".parse::<Backend>().unwrap(), Backend::Pulse);
      assert_eq!("test".parse::<Backend>().unwrap(), Backend::Synthetic);
      assert!("nope".parse::<Backend>().is_err());
      for b in Backend::ALL {
         assert_eq!(b.name().parse::<Backend>().unwrap(), b);
      }
   }

   #[test]
   fn decode_formats() {
      let mut out = [0.0; 2];
      assert_eq!(SampleFormat::S16.decode(&[0x00, 0x80, 0xff, 0x7f], &mut out), 2);
      assert_eq!(out[0], -1.0);
      assert!((out[1] - 1.0).abs() < 1e-4);
      assert_eq!(SampleFormat::F32.decode(&0.5f32.to_le_bytes(), &mut out), 1);
      assert_eq!(out[0], 0.5);
      // trailing partial sample and short output are ignored
      assert_eq!(SampleFormat::S16.decode(&[1, 2, 3], &mut out[..1]), 1);
   }

   #[test]
   fn synthetic_paces_and_normalizes() {
      let mut s = open(&SourceConfig { backend: Backend::Synthetic, ..Default::default() }).unwrap();
      let mut buf = vec![0.0; 4096];
      let start = std::time::Instant::now();
      let mut total = 0;
      while start.elapsed() < Duration::from_millis(200) {
         let n = s.read(&mut buf).unwrap();
         assert_eq!(n % 2, 0);
         assert!(buf[..n].iter().all(|x| x.abs() <= 1.0));
         total += n;
      }
      // ~44100 * 2 * 0.2 samples, give or take scheduling
      assert!((10_000..30_000).contains(&total), "{total}");
   }
}
