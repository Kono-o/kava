//! Band planning: the cutoff/EQ half of `cava_init`, with C's numeric types kept.
//!
//! Comments name the C expressions; casts are deliberate (`as f32` where C computes in
//! `float`, integer division where C divides ints).

use crate::Config;

#[derive(Clone, Debug)]
pub(crate) struct Plan {
   pub fft_size: usize,
   pub bass_size: usize,
   pub lower: Vec<i32>,
   pub upper: Vec<i32>,
   pub eq: Vec<f64>,
   pub cut_off_frequency: Vec<f32>,
   /// Bars `< bass_bars` read the bass FFT.
   pub bass_bars: usize,
}

impl Plan {
   /// Assumes `cfg.validate()` passed.
   pub fn new(cfg: &Config) -> Self {
      let bars = cfg.bars;
      let rate = cfg.sample_rate;
      let fft_size = cfg.fft_size();
      let bass_size = fft_size * 2;
      let (fft_i, bass_i) = (fft_size as i32, bass_size as i32);

      let mut lower = vec![0_i32; bars + 1];
      let mut upper = vec![0_i32; bars + 1];
      let mut cof = vec![0_f32; bars + 1];
      let mut relative = vec![0_f32; bars + 1];

      let lower_cut_off = cfg.low_cutoff as i32;
      let upper_cut_off = cfg.high_cutoff as i32;
      let bass_cut_off = cfg.bass_cutoff as i32;

      // log10((float)lo / (float)hi) / (1 / ((float)bars + 1) - 1)
      let frequency_constant = ((lower_cut_off as f32 / upper_cut_off as f32) as f64).log10()
         / (1.0_f32 / (bars as f32 + 1.0) - 1.0) as f64;

      let mut bass_bars: i32 = 0;
      let mut first_bar = true;

      // float min_bandwidth = rate / FFTbassbufferSize;  (unsigned integer division)
      let min_bandwidth = (rate / bass_size as u32) as f32;
      let half_rate = (rate / 2) as f32;

      for n in 0..=bars {
         let mut bdc = -frequency_constant;
         bdc += ((n as f32 + 1.0) / (bars as f32 + 1.0)) as f64 * frequency_constant;
         cof[n] = (upper_cut_off as f64 * 10_f64.powf(bdc)) as f32;

         if n > 0 && cof[n - 1] >= cof[n] {
            cof[n] = cof[n - 1] + min_bandwidth;
         }

         // remember nyquist! (float / unsigned int)
         relative[n] = cof[n] / half_rate;

         if cof[n] < bass_cut_off as f32 {
            // BASS
            lower[n] = (relative[n] * (bass_i / 2) as f32) as i32;
            bass_bars += 1;
            if bass_bars > 1 {
               first_bar = false;
            }
            if lower[n] > bass_i / 2 {
               lower[n] = bass_i / 2;
            }
         } else {
            // MID + TREBLE
            lower[n] = ((relative[n] * (fft_i / 2) as f32) as f64).ceil() as i32;
            if n as i32 == bass_bars {
               first_bar = true;
               if n > 0 {
                  upper[n - 1] = (relative[n] * (bass_i / 2) as f32 - 1.0) as i32;
               }
            } else {
               first_bar = false;
            }
            if lower[n] > fft_i / 2 {
               lower[n] = fft_i / 2;
            }
         }

         if n > 0 {
            if !first_bar {
               upper[n - 1] = lower[n] - 1;

               // push the spectrum up if the exponential function "clumps" in the bass
               if lower[n] <= lower[n - 1] {
                  let limit = if (n as i32) < bass_bars { bass_i / 2 + 1 } else { fft_i / 2 + 1 };
                  if lower[n - 1] + 1 < limit {
                     lower[n] = lower[n - 1] + 1;
                     upper[n - 1] = lower[n] - 1;
                  }
               }
            } else if upper[n - 1] < lower[n - 1] {
               upper[n - 1] = lower[n - 1] + 1;
            }
         }

         // actual cutoff frequency
         relative[n] = if (n as i32) < bass_bars {
            lower[n] as f32 / (bass_size as f32 / 2.0)
         } else {
            lower[n] as f32 / (fft_size as f32 / 2.0)
         };
         cof[n] = relative[n] * (rate as f32 / 2.0);
      }

      // hard coded eq
      let eq = (0..bars)
         .map(|n| {
            let mut eq = 1.0 / 2_f64.powf(28.0);
            eq *= (cof[n + 1] as f64).powf(0.85);
            eq /= if (n as i32) < bass_bars {
               (bass_size as f64).log2()
            } else {
               (fft_size as f64).log2()
            };
            eq / (upper[n] - lower[n] + 1) as f64
         })
         .collect();

      Self {
         fft_size,
         bass_size,
         lower,
         upper,
         eq,
         cut_off_frequency: cof,
         bass_bars: bass_bars.max(0) as usize,
      }
   }
}
