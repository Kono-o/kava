//! # kava
//!
//! Capture audio and turn it into bar heights, the way cava does: a background thread fills a
//! sample buffer, and every [`Kava::frame`] call takes one display frame's worth of samples and
//! runs the analyzer on them. Calling it at your display rate gives cava's exact feel, since
//! cava's smoothing and autosens adapt to how often analysis runs.
//!
//! ```no_run
//! use kava::{Kava, SourceConfig, AnalyzerConfig};
//!
//! let mut kava = Kava::open(SourceConfig::default(), AnalyzerConfig::default())?;
//! loop {
//!    let frame = kava.frame(60.0);
//!    println!("{:?}", frame.left());
//!    std::thread::sleep(std::time::Duration::from_millis(16));
//! }
//! # Ok::<(), kava::Error>(())
//! ```

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};

pub use kava_core::{self as core, Analyzer, ChannelCount, Config as AnalyzerConfig, Frame, filters};
pub use kava_input::{self as input, AudioSource, Backend, SampleFormat, SourceConfig, SourceError};

/// cava's capture chunk (`BUFFER_SIZE`): frames per read, and the threshold below which a
/// frame budget counts as "high framerate".
const CHUNK_FRAMES: usize = 512;

/// Frames of mono history kept for [`Kava::waveform`].
pub const WAVEFORM_CAPACITY: usize = 8192;

/// Errors from [`Kava`].
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
   /// Opening or reading the source failed.
   Source(SourceError),
   /// Analyzer configuration rejected.
   Config(kava_core::Error),
   /// Restart requested on a source given as an object.
   NotRestartable,
}

impl std::fmt::Display for Error {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match self {
         Self::Source(e) => write!(f, "{e}"),
         Self::Config(e) => write!(f, "{e}"),
         Self::NotRestartable => f.write_str("this source was supplied directly and cannot be reopened"),
      }
   }
}

impl std::error::Error for Error {}

impl From<SourceError> for Error {
   fn from(e: SourceError) -> Self {
      Self::Source(e)
   }
}

impl From<kava_core::Error> for Error {
   fn from(e: kava_core::Error) -> Self {
      Self::Config(e)
   }
}

/// What the capture thread is reading from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
   /// Backend in use.
   pub backend: Backend,
   /// Human-readable device.
   pub description: String,
   /// Negotiated sample rate.
   pub sample_rate: u32,
   /// Negotiated channels.
   pub channels: ChannelCount,
}

#[derive(Default)]
struct Buffers {
   /// cava's `cava_in`: samples not yet analyzed, oldest first.
   pending: Vec<f32>,
   capacity: usize,
   /// Mono ring of the newest samples.
   wave: Vec<f32>,
   wave_head: usize,
   error: Option<SourceError>,
}

struct Shared {
   buffers: Mutex<Buffers>,
   stop: AtomicBool,
}

impl Shared {
   fn lock(&self) -> MutexGuard<'_, Buffers> {
      self.buffers.lock().unwrap_or_else(|e| e.into_inner())
   }
}

/// Audio capture plus analysis.
pub struct Kava {
   analyzer: Analyzer,
   shared: Arc<Shared>,
   thread: Option<JoinHandle<()>>,
   source_cfg: Option<SourceConfig>,
   info: SourceInfo,
   staging: Vec<f32>,
}

impl std::fmt::Debug for Kava {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      f.debug_struct("Kava").field("source", &self.info).field("analyzer", &self.analyzer).finish_non_exhaustive()
   }
}

impl Kava {
   /// Open `source` and start capturing. The analyzer's sample rate and channels are taken
   /// from the opened stream; a high cutoff above its Nyquist frequency is lowered to fit.
   pub fn open(source: SourceConfig, analyzer: AnalyzerConfig) -> Result<Self, Error> {
      let src = kava_input::open(&source)?;
      let mut kava = Self::with_source(src, analyzer)?;
      kava.source_cfg = Some(source);
      Ok(kava)
   }

   /// Start capturing from an already-open source.
   pub fn with_source(source: Box<dyn AudioSource>, analyzer: AnalyzerConfig) -> Result<Self, Error> {
      let info = SourceInfo {
         backend: source.backend(),
         description: source.description().to_string(),
         sample_rate: source.sample_rate(),
         channels: source.channels(),
      };
      let analyzer = Analyzer::with_config(fit(analyzer, &info))?;
      let shared = Arc::new(Shared {
         buffers: Mutex::new(Buffers {
            capacity: analyzer.config().input_buffer_size(),
            wave: vec![0.0; WAVEFORM_CAPACITY],
            ..Buffers::default()
         }),
         stop: AtomicBool::new(false),
      });
      let thread = spawn_capture(source, shared.clone())?;
      Ok(Self { analyzer, shared, thread: Some(thread), source_cfg: None, info, staging: Vec::new() })
   }

   /// Analyze one display frame. `framerate` is how often you call this (frames per second);
   /// it sets the sample budget exactly like cava's main loop.
   pub fn frame(&mut self, framerate: f64) -> &Frame {
      let ch = self.info.channels.count();
      let samples_per_frame = if framerate > 0.0 { (self.info.sample_rate as f64 / framerate) as usize } else { usize::MAX };
      let high_framerate = samples_per_frame < CHUNK_FRAMES;
      {
         let mut buf = self.shared.lock();
         let counter = buf.pending.len();
         let mut use_n = counter;
         if high_framerate {
            use_n = (samples_per_frame * ch).min(counter);
            // overflow: we are behind, catch up
            if counter > CHUNK_FRAMES * ch + use_n {
               use_n = counter - CHUNK_FRAMES * ch;
            }
         }
         use_n = use_n / ch * ch;
         self.staging.clear();
         self.staging.extend(buf.pending.drain(..use_n));
      }
      self.analyzer.process(&self.staging)
   }

   /// The last analyzed frame.
   pub fn last_frame(&self) -> &Frame {
      self.analyzer.frame()
   }

   /// Copy the newest `out.len()` mono samples (oldest first, normalized) into `out`. Up to
   /// [`WAVEFORM_CAPACITY`].
   pub fn waveform(&self, out: &mut [f32]) {
      let buf = self.shared.lock();
      let n = out.len().min(WAVEFORM_CAPACITY);
      let start = (buf.wave_head + WAVEFORM_CAPACITY - n) % WAVEFORM_CAPACITY;
      let len = out.len();
      out[..len - n].fill(0.0);
      for (i, o) in out[len - n..].iter_mut().enumerate() {
         *o = buf.wave[(start + i) % WAVEFORM_CAPACITY];
      }
   }

   /// The analyzer (for read-only inspection: band edges, sensitivity, config).
   pub fn analyzer(&self) -> &Analyzer {
      &self.analyzer
   }

   /// Replace the analyzer configuration; sample rate and channels stay the source's.
   pub fn set_config(&mut self, cfg: AnalyzerConfig) -> Result<(), Error> {
      self.analyzer.set_config(fit(cfg, &self.info))?;
      self.shared.lock().capacity = self.analyzer.config().input_buffer_size();
      Ok(())
   }

   /// Current analyzer configuration.
   pub fn config(&self) -> &AnalyzerConfig {
      self.analyzer.config()
   }

   /// The source being captured.
   pub fn source(&self) -> &SourceInfo {
      &self.info
   }

   /// The error that stopped capture, if it stopped.
   pub fn error(&self) -> Option<SourceError> {
      self.shared.lock().error.clone()
   }

   /// Whether the capture thread is running.
   pub fn is_running(&self) -> bool {
      self.thread.as_ref().is_some_and(|t| !t.is_finished())
   }

   /// Stop capture and reopen the source (e.g. after an error or a device change). The
   /// analyzer's state is kept unless the stream's format changed.
   pub fn restart(&mut self) -> Result<(), Error> {
      let cfg = self.source_cfg.clone().ok_or(Error::NotRestartable)?;
      self.stop();
      let src = kava_input::open(&cfg)?;
      self.info = SourceInfo {
         backend: src.backend(),
         description: src.description().to_string(),
         sample_rate: src.sample_rate(),
         channels: src.channels(),
      };
      self.analyzer.set_config(fit(self.analyzer.config().clone(), &self.info))?;
      self.shared = Arc::new(Shared {
         buffers: Mutex::new(Buffers {
            capacity: self.analyzer.config().input_buffer_size(),
            wave: vec![0.0; WAVEFORM_CAPACITY],
            ..Buffers::default()
         }),
         stop: AtomicBool::new(false),
      });
      self.thread = Some(spawn_capture(src, self.shared.clone())?);
      Ok(())
   }

   /// Switch to another source configuration.
   pub fn set_source(&mut self, cfg: SourceConfig) -> Result<(), Error> {
      self.source_cfg = Some(cfg);
      self.restart()
   }

   fn stop(&mut self) {
      self.shared.stop.store(true, Ordering::Relaxed);
      if let Some(t) = self.thread.take() {
         let _ = t.join();
      }
   }
}

impl Drop for Kava {
   fn drop(&mut self) {
      self.stop();
   }
}

fn fit(mut cfg: AnalyzerConfig, info: &SourceInfo) -> AnalyzerConfig {
   cfg.sample_rate = info.sample_rate;
   cfg.channels = info.channels;
   let nyquist = info.sample_rate / 2;
   if cfg.high_cutoff > nyquist {
      cfg.high_cutoff = nyquist;
   }
   if cfg.low_cutoff >= cfg.high_cutoff {
      cfg.low_cutoff = (cfg.high_cutoff / 2).max(1);
   }
   cfg.bars = cfg.bars.clamp(1, cfg.max_bars());
   cfg
}

fn spawn_capture(mut source: Box<dyn AudioSource>, shared: Arc<Shared>) -> Result<JoinHandle<()>, Error> {
   thread::Builder::new()
      .name("kava-capture".into())
      .spawn(move || {
         let ch = source.channels().count();
         let mut chunk = vec![0.0f32; CHUNK_FRAMES * ch];
         while !shared.stop.load(Ordering::Relaxed) {
            let n = match source.read(&mut chunk) {
               Ok(n) => n,
               Err(e) => {
                  shared.lock().error = Some(e);
                  return;
               }
            };
            if n == 0 {
               continue;
            }
            let samples = &chunk[..n];
            let mut buf = shared.lock();
            // cava: on overflow, discard everything and start over
            if buf.pending.len() + n > buf.capacity {
               buf.pending.clear();
            }
            buf.pending.extend_from_slice(samples);
            let mut head = buf.wave_head;
            for frame in samples.chunks_exact(ch) {
               buf.wave[head] = frame.iter().sum::<f32>() / ch as f32;
               head = (head + 1) % WAVEFORM_CAPACITY;
            }
            buf.wave_head = head;
         }
      })
      .map_err(|e| Error::Source(SourceError::Stream { backend: Backend::Auto, message: format!("spawning capture thread: {e}") }))
}

#[cfg(test)]
mod tests {
   use super::*;
   use std::time::Duration;

   fn synthetic() -> Kava {
      Kava::open(SourceConfig { backend: Backend::Synthetic, ..Default::default() }, AnalyzerConfig::default()).unwrap()
   }

   #[test]
   fn frames_light_up() {
      let mut k = synthetic();
      let mut peak = 0.0f32;
      for _ in 0..40 {
         thread::sleep(Duration::from_millis(16));
         peak = peak.max(k.frame(60.0).bars.iter().copied().fold(0.0, f32::max));
      }
      assert!(peak > 0.05, "{peak}");
      assert!(k.is_running());
      assert_eq!(k.error(), None);
      let mut wave = vec![0.0; 256];
      k.waveform(&mut wave);
      assert!(wave.iter().any(|&s| s != 0.0));
   }

   #[test]
   fn high_framerate_budget_and_reconfig() {
      let mut k = synthetic();
      thread::sleep(Duration::from_millis(50));
      k.frame(240.0);
      k.set_config(AnalyzerConfig { bars: 80, high_cutoff: 1_000_000, ..AnalyzerConfig::default() }).unwrap();
      assert_eq!(k.config().high_cutoff, 22_050);
      assert_eq!(k.frame(240.0).bars.len(), 160);
      k.restart().unwrap();
      assert!(k.is_running());
   }

   #[test]
   fn drop_is_prompt() {
      let k = synthetic();
      let t = std::time::Instant::now();
      drop(k);
      assert!(t.elapsed() < Duration::from_millis(500));
   }
}
