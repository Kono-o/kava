//! `cava_execute`, ported.

use std::f64::consts::PI;
use std::fmt;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::plan::Plan;
use crate::{ChannelCount, Config, Error, Result, SAMPLE_SCALE};

/// Result of one [`Analyzer::process`] call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
   /// Bar heights, `bars * channels` long: every left bar, then every right bar (cava's
   /// order). `0..=1` with autosens; unbounded without.
   pub bars: Vec<f32>,
   /// Channel layout of `bars`.
   pub channels: ChannelCount,
   /// Every new sample in this call was exactly zero (or there were none).
   pub silent: bool,
   /// Autosens gain after this frame (`1.0` when autosens is off).
   pub sensitivity: f64,
}

impl Frame {
   /// Bars per channel.
   pub fn per_channel(&self) -> usize {
      self.bars.len() / self.channels.count()
   }

   /// Left (or mono) bars.
   pub fn left(&self) -> &[f32] {
      &self.bars[..self.per_channel()]
   }

   /// Right bars, for stereo input.
   pub fn right(&self) -> Option<&[f32]> {
      match self.channels {
         ChannelCount::Mono => None,
         ChannelCount::Stereo => Some(&self.bars[self.per_channel()..]),
      }
   }
}

struct Fft {
   len: usize,
   plan: Arc<dyn RealToComplex<f64>>,
   window: Vec<f64>,
   input: Vec<f64>,
   scratch: Vec<Complex<f64>>,
   out_l: Vec<Complex<f64>>,
   out_r: Vec<Complex<f64>>,
}

impl Fft {
   fn new(planner: &mut RealFftPlanner<f64>, len: usize) -> Self {
      let plan = planner.plan_fft_forward(len);
      // Hann window: 0.5 * (1 - cos(2 * M_PI * i / (N - 1)))
      let window = (0..len).map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / (len - 1) as f64).cos())).collect();
      Self {
         len,
         input: plan.make_input_vec(),
         scratch: plan.make_scratch_vec(),
         out_l: plan.make_output_vec(),
         out_r: plan.make_output_vec(),
         window,
         plan,
      }
   }

   /// Window channel `ch` (0 = left/mono) of the newest-first `buffer` and transform it.
   fn run(&mut self, buffer: &[f64], channels: usize, ch: usize) {
      // stereo: in_r_raw[n] = input_buffer[n*2], in_l_raw[n] = input_buffer[n*2+1]
      let offset = if channels == 2 { 1 - ch } else { 0 };
      for (i, x) in self.input.iter_mut().enumerate() {
         *x = self.window[i] * buffer[i * channels + offset];
      }
      let out = if ch == 0 { &mut self.out_l } else { &mut self.out_r };
      // Lengths come from the plan itself, so this cannot fail.
      let _ = self.plan.process_with_scratch(&mut self.input, out, &mut self.scratch);
   }
}

/// cava's analyzer: feed interleaved samples, get smoothed bar heights.
pub struct Analyzer {
   cfg: Config,
   plan: Plan,
   bass: Fft,
   mid: Fft,
   /// Newest sample first, `bass_size * channels` long.
   input_buffer: Vec<f64>,
   fall: Vec<f64>,
   mem: Vec<f64>,
   peak: Vec<f64>,
   prev: Vec<f64>,
   out: Vec<f64>,
   sens: f64,
   sens_init: bool,
   framerate: f64,
   frame_skip: u32,
   frame: Frame,
}

impl fmt::Debug for Analyzer {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.debug_struct("Analyzer")
         .field("config", &self.cfg)
         .field("sensitivity", &self.sens)
         .field("framerate", &self.framerate)
         .finish_non_exhaustive()
   }
}

impl Analyzer {
   /// cava's defaults (32 bars, 50-10000 Hz, noise reduction 0.77, autosens) for a format.
   pub fn new(sample_rate: u32, channels: ChannelCount) -> Result<Self> {
      Self::with_config(Config::new(sample_rate, channels))
   }

   /// An analyzer for `cfg`.
   pub fn with_config(cfg: Config) -> Result<Self> {
      cfg.validate()?;
      let plan = Plan::new(&cfg);
      let mut planner = RealFftPlanner::new();
      let bass = Fft::new(&mut planner, plan.bass_size);
      let mid = Fft::new(&mut planner, plan.fft_size);
      let total = cfg.bars * cfg.channels.count();
      Ok(Self {
         input_buffer: vec![0.0; cfg.input_buffer_size()],
         fall: vec![0.0; total],
         mem: vec![0.0; total],
         peak: vec![0.0; total],
         prev: vec![0.0; total],
         out: vec![0.0; total],
         sens: 1.0,
         sens_init: true,
         framerate: 75.0,
         frame_skip: 1,
         frame: Frame {
            bars: vec![0.0; total],
            channels: cfg.channels,
            silent: true,
            sensitivity: 1.0,
         },
         bass,
         mid,
         plan,
         cfg,
      })
   }

   /// Current configuration.
   pub fn config(&self) -> &Config {
      &self.cfg
   }

   /// Apply a new configuration. Changes to format, bars or cutoffs rebuild the band plan and
   /// reset all smoothing state (like restarting cava); tuning-only changes keep state.
   pub fn set_config(&mut self, cfg: Config) -> Result<()> {
      cfg.validate()?;
      let rebuild = cfg.sample_rate != self.cfg.sample_rate
         || cfg.channels != self.cfg.channels
         || cfg.bars != self.cfg.bars
         || cfg.low_cutoff != self.cfg.low_cutoff
         || cfg.high_cutoff != self.cfg.high_cutoff
         || cfg.bass_cutoff != self.cfg.bass_cutoff;
      if rebuild {
         *self = Self::with_config(cfg)?;
      } else {
         if !cfg.autosens {
            self.sens = 1.0;
         }
         self.cfg = cfg;
      }
      Ok(())
   }

   fn update(&mut self, f: impl FnOnce(&mut Config)) -> Result<()> {
      let mut cfg = self.cfg.clone();
      f(&mut cfg);
      self.set_config(cfg)
   }

   /// Bars per channel (rebuilds).
   pub fn set_bars(&mut self, bars: usize) -> Result<()> {
      self.update(|c| c.bars = bars)
   }

   /// Frequency range in Hz (rebuilds).
   pub fn set_cutoffs(&mut self, low: u32, high: u32) -> Result<()> {
      self.update(|c| {
         c.low_cutoff = low;
         c.high_cutoff = high;
      })
   }

   /// Bass FFT split frequency in Hz (rebuilds).
   pub fn set_bass_cutoff(&mut self, hz: u32) -> Result<()> {
      self.update(|c| c.bass_cutoff = hz)
   }

   /// Input format (rebuilds).
   pub fn set_format(&mut self, sample_rate: u32, channels: ChannelCount) -> Result<()> {
      self.update(|c| {
         c.sample_rate = sample_rate;
         c.channels = channels;
      })
   }

   /// Toggle automatic sensitivity. Turning it off resets the gain to 1.
   pub fn set_autosens(&mut self, on: bool) {
      let _ = self.update(|c| c.autosens = on);
   }

   /// Smoothing strength (cava's `noise_reduction`).
   pub fn set_noise_reduction(&mut self, value: f64) -> Result<()> {
      self.update(|c| c.noise_reduction = value)
   }

   /// Fall-speed multiplier (kava extension, `1.0` = cava).
   pub fn set_gravity(&mut self, value: f64) -> Result<()> {
      self.update(|c| c.gravity = value)
   }

   /// Integral-memory multiplier (kava extension, `1.0` = cava).
   pub fn set_integral(&mut self, value: f64) -> Result<()> {
      self.update(|c| c.integral = value)
   }

   /// Clear smoothing, autosens and the sample history.
   pub fn reset(&mut self) {
      for v in [&mut self.fall, &mut self.mem, &mut self.peak, &mut self.prev, &mut self.out, &mut self.input_buffer] {
         v.fill(0.0);
      }
      self.frame.bars.fill(0.0);
      self.sens = 1.0;
      self.sens_init = true;
      self.framerate = 75.0;
      self.frame_skip = 1;
   }

   /// Cutoff frequency of each band edge, `bars + 1` values (cava's `cut_off_frequency`).
   pub fn band_edges(&self) -> &[f32] {
      &self.plan.cut_off_frequency
   }

   /// Band plan internals `(lower bins, upper bins, eq, bass bars)`, for parity tests.
   #[doc(hidden)]
   pub fn plan_internals(&self) -> (&[i32], &[i32], &[f64], usize) {
      let n = self.cfg.bars;
      (&self.plan.lower[..n], &self.plan.upper[..n], &self.plan.eq, self.plan.bass_bars)
   }

   /// cava's running estimate of how often [`process`](Self::process) is called (Hz).
   pub fn framerate_estimate(&self) -> f64 {
      self.framerate
   }

   /// Current autosens gain.
   pub fn sensitivity(&self) -> f64 {
      self.sens
   }

   /// The last frame produced.
   pub fn frame(&self) -> &Frame {
      &self.frame
   }

   /// Analyze new interleaved samples normalized to `-1.0..=1.0`. An empty slice still
   /// advances smoothing (cava calls this "frame skip").
   pub fn process(&mut self, samples: &[f32]) -> &Frame {
      let silent = self.ingest(samples.iter().map(|&s| s as f64 * SAMPLE_SCALE));
      self.execute(silent);
      for (dst, &src) in self.frame.bars.iter_mut().zip(&self.out) {
         *dst = src as f32;
      }
      self.frame.silent = silent;
      self.frame.sensitivity = if self.cfg.autosens { self.sens } else { 1.0 };
      &self.frame
   }

   /// [`process`](Self::process) for samples already on cava's int16 scale, returning the
   /// unconverted `f64` output. Exists for bit-level comparison with the C code.
   #[doc(hidden)]
   pub fn process_raw(&mut self, samples: &[f64]) -> &[f64] {
      let silent = self.ingest(samples.iter().copied());
      self.execute(silent);
      &self.out
   }

   /// Shift `samples` into the history (newest first) and update the framerate estimate.
   /// Returns whether every new sample was zero.
   fn ingest(&mut self, samples: impl ExactSizeIterator<Item = f64>) -> bool {
      let size = self.input_buffer.len();
      let new_samples = samples.len().min(size);
      if new_samples == 0 {
         self.frame_skip = self.frame_skip.saturating_add(1);
         return true;
      }

      // (double)(rate * frame_skip) / (new_samples / channels) / 64.0 -- unsigned product,
      // integer division. Deviation: cava divides by zero (and turns every later frame into
      // NaN) when fewer samples than channels arrive; kava skips the estimate instead.
      let frames = new_samples / self.cfg.channels.count();
      if frames > 0 {
         self.framerate -= self.framerate / 64.0;
         let rate_skip = self.cfg.sample_rate.wrapping_mul(self.frame_skip) as f64;
         self.framerate += rate_skip / frames as f64 / 64.0;
         self.frame_skip = 1;
      }

      self.input_buffer.copy_within(0..size - new_samples, new_samples);
      let mut silent = true;
      for (n, s) in samples.take(new_samples).enumerate() {
         self.input_buffer[new_samples - n - 1] = s;
         if s != 0.0 {
            silent = false;
         }
      }
      silent
   }

   fn execute(&mut self, silence: bool) {
      let channels = self.cfg.channels.count();
      let bars = self.cfg.bars;

      self.bass.run(&self.input_buffer, channels, 0);
      self.mid.run(&self.input_buffer, channels, 0);
      if channels == 2 {
         self.bass.run(&self.input_buffer, channels, 1);
         self.mid.run(&self.input_buffer, channels, 1);
      }

      // separate frequency bands
      for n in 0..bars {
         let fft = if n < self.plan.bass_bars { &self.bass } else { &self.mid };
         let last = fft.len as i32 / 2;
         let lo = self.plan.lower[n].max(0);
         let hi = self.plan.upper[n].min(last);
         let band = |out: &[Complex<f64>]| -> f64 {
            let mut sum = 0.0;
            for i in lo..=hi {
               let c = out[i as usize];
               sum += c.re.hypot(c.im);
            }
            sum
         };
         self.out[n] = band(&fft.out_l) * self.plan.eq[n];
         if channels == 2 {
            self.out[n + bars] = band(&fft.out_r) * self.plan.eq[n];
         }
      }

      let autosens = self.cfg.autosens;
      if autosens {
         for v in &mut self.out {
            *v *= self.sens;
         }
      }

      // smoothing
      let nr = self.cfg.noise_reduction;
      let framerate_mod = 66.0 / self.framerate;
      let gravity_mod = framerate_mod.powf(2.5) * 2.0 / nr * self.cfg.gravity;
      let integral_mod = framerate_mod.powf(0.1);
      let integral = self.cfg.integral;
      let mut overshoot = false;

      for n in 0..self.out.len() {
         let mut v = self.out[n];
         // falloff
         if v < self.prev[n] && nr > 0.1 {
            v = self.peak[n] * (1.0 - (self.fall[n] * self.fall[n] * gravity_mod));
            if v < 0.0 {
               v = 0.0;
            }
            self.fall[n] += 0.028;
         } else {
            self.peak[n] = v;
            self.fall[n] = 0.0;
         }
         self.prev[n] = v;

         // integral
         v += self.mem[n] * nr * integral / integral_mod;
         self.mem[n] = v;

         if autosens && v > 1.0 {
            overshoot = true;
            v = 1.0;
         }
         self.out[n] = v;
      }

      // automatic sensitivity adjustment
      if autosens {
         if overshoot {
            self.sens *= 1.0 - (0.02 * framerate_mod);
            self.sens_init = false;
         } else if !silence {
            self.sens *= 1.0 + (0.001 * framerate_mod * 1.0);
            if self.sens_init {
               self.sens *= 1.0 + (0.1 * framerate_mod);
            }
         }
      }
   }
}

/// Convenience: build an analyzer, mapping config errors.
impl TryFrom<Config> for Analyzer {
   type Error = Error;

   fn try_from(cfg: Config) -> Result<Self> {
      Self::with_config(cfg)
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn silence_is_zero() {
      let mut a = Analyzer::new(44_100, ChannelCount::Stereo).unwrap();
      for _ in 0..10 {
         let f = a.process(&[0.0; 1470]);
         assert!(f.silent);
         assert!(f.bars.iter().all(|&b| b == 0.0));
      }
      assert_eq!(a.sensitivity(), 1.0);
   }

   #[test]
   fn tone_lights_its_band() {
      let mut a = Analyzer::new(44_100, ChannelCount::Mono).unwrap();
      let edges = a.band_edges().to_vec();
      let freq = 1000.0;
      let mut t = 0usize;
      for _ in 0..200 {
         let chunk: Vec<f32> = (0..735)
            .map(|i| (0.5 * (2.0 * PI * freq * (t + i) as f64 / 44_100.0).sin()) as f32)
            .collect();
         t += 735;
         a.process(&chunk);
      }
      let bars = a.frame().left().to_vec();
      let loudest = bars.iter().enumerate().max_by(|x, y| x.1.total_cmp(y.1)).unwrap().0;
      assert!(edges[loudest] <= freq as f32 * 1.1 && edges[loudest + 1] >= freq as f32 * 0.9, "{loudest} {edges:?}");
   }

   #[test]
   fn config_errors() {
      assert_eq!(Analyzer::new(0, ChannelCount::Mono).unwrap_err(), Error::SampleRate(0));
      let cfg = Config { bars: 0, ..Config::default() };
      assert!(matches!(Analyzer::with_config(cfg), Err(Error::Bars { .. })));
      let cfg = Config { high_cutoff: 30_000, ..Config::default() };
      assert!(matches!(Analyzer::with_config(cfg), Err(Error::Nyquist { .. })));
      let cfg = Config { low_cutoff: 500, high_cutoff: 400, ..Config::default() };
      assert!(matches!(Analyzer::with_config(cfg), Err(Error::CutoffOrder { .. })));
      let cfg = Config { noise_reduction: f64::NAN, ..Config::default() };
      assert!(matches!(Analyzer::with_config(cfg), Err(Error::Parameter { .. })));
   }

   #[test]
   fn tuning_keeps_state_rebuild_resets() {
      let mut a = Analyzer::new(48_000, ChannelCount::Stereo).unwrap();
      a.process(&vec![0.3; 2048]);
      let s = a.sensitivity();
      a.set_gravity(2.0).unwrap();
      assert_eq!(a.sensitivity(), s);
      a.set_bars(64).unwrap();
      assert_eq!(a.sensitivity(), 1.0);
      assert_eq!(a.frame().bars.len(), 128);
      assert_eq!(a.band_edges().len(), 65);
   }

   #[test]
   fn oversized_and_tiny_inputs() {
      let mut a = Analyzer::new(44_100, ChannelCount::Stereo).unwrap();
      a.process(&vec![0.1; 100_000]);
      a.process(&[0.1]); // fewer samples than channels
      a.process(&[]);
      let f = a.process(&[0.2; 64]);
      assert!(f.bars.iter().all(|b| !b.is_nan()));
   }
}
