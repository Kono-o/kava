use crate::{Error, MAX_SAMPLE_RATE, Result};

/// Mono or stereo input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChannelCount {
   /// One channel.
   Mono,
   /// Two interleaved channels (left first).
   #[default]
   Stereo,
}

impl ChannelCount {
   /// Number of channels.
   pub const fn count(self) -> usize {
      match self {
         Self::Mono => 1,
         Self::Stereo => 2,
      }
   }

   /// From a channel count (`1` or `2`).
   pub const fn from_count(n: usize) -> Option<Self> {
      match n {
         1 => Some(Self::Mono),
         2 => Some(Self::Stereo),
         _ => None,
      }
   }
}

/// Everything [`Analyzer`](crate::Analyzer) needs. Defaults are cava's.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
   /// Input sample rate in Hz.
   pub sample_rate: u32,
   /// Input channels.
   pub channels: ChannelCount,
   /// Bars per channel.
   pub bars: usize,
   /// Lowest frequency shown (Hz).
   pub low_cutoff: u32,
   /// Highest frequency shown (Hz).
   pub high_cutoff: u32,
   /// Bars below this frequency use the double-length bass FFT (cava hardcodes 100).
   pub bass_cutoff: u32,
   /// Automatic sensitivity: keeps bars within `0..=1`.
   pub autosens: bool,
   /// Smoothing strength, `0..1` (cava's `noise_reduction`; `<= 0.1` disables falloff).
   pub noise_reduction: f64,
   /// kava extension: multiplier on cava's fall speed. `1.0` is cava.
   pub gravity: f64,
   /// kava extension: multiplier on cava's integral memory. `1.0` is cava; values above
   /// roughly `1 / noise_reduction` make bars grow without bound.
   pub integral: f64,
}

impl Default for Config {
   fn default() -> Self {
      Self {
         sample_rate: 44_100,
         channels: ChannelCount::Stereo,
         bars: 32,
         low_cutoff: 50,
         high_cutoff: 10_000,
         bass_cutoff: 100,
         autosens: true,
         noise_reduction: 0.77,
         gravity: 1.0,
         integral: 1.0,
      }
   }
}

impl Config {
   /// cava's defaults for a given format.
   pub fn new(sample_rate: u32, channels: ChannelCount) -> Self {
      Self { sample_rate, channels, ..Self::default() }
   }

   /// Size of the mid/treble FFT for this sample rate (the bass FFT is twice as long).
   pub fn fft_size(&self) -> usize {
      fft_buffer_size(self.sample_rate)
   }

   /// Most bars the FFT can resolve at this sample rate.
   pub fn max_bars(&self) -> usize {
      self.fft_size() / 2 + 1
   }

   /// Samples (all channels) the analyzer keeps; feeding more per call than this discards the
   /// oldest.
   pub fn input_buffer_size(&self) -> usize {
      self.fft_size() * 2 * self.channels.count()
   }

   /// Check every field the way `cava_init` does (plus finiteness of the tuning values).
   pub fn validate(&self) -> Result<()> {
      let rate = self.sample_rate;
      if !(1..=MAX_SAMPLE_RATE).contains(&rate) {
         return Err(Error::SampleRate(rate));
      }
      let max = self.max_bars();
      if self.bars < 1 || self.bars > max {
         return Err(Error::Bars { bars: self.bars, max });
      }
      if self.low_cutoff < 1 || self.high_cutoff < 1 || self.bass_cutoff < 1 {
         return Err(Error::CutoffZero);
      }
      if self.low_cutoff >= self.high_cutoff {
         return Err(Error::CutoffOrder { low: self.low_cutoff, high: self.high_cutoff });
      }
      if self.high_cutoff > rate / 2 {
         return Err(Error::Nyquist { high: self.high_cutoff, nyquist: rate / 2 });
      }
      for (name, value) in [
         ("noise_reduction", self.noise_reduction),
         ("gravity", self.gravity),
         ("integral", self.integral),
      ] {
         if !value.is_finite() || value < 0.0 {
            return Err(Error::Parameter { name, value });
         }
      }
      Ok(())
   }
}

/// cava's FFT length: 512 at <= 8125 Hz, doubling per rate band up to 64x.
pub(crate) fn fft_buffer_size(rate: u32) -> usize {
   let mult = match rate {
      0..=8125 => 1,
      8126..=16250 => 2,
      16251..=32500 => 4,
      32501..=75000 => 8,
      75001..=150000 => 16,
      150001..=300000 => 32,
      _ => 64,
   };
   512 * mult
}
