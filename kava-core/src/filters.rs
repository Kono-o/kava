//! cava's bar post-processing (from `cava.c`), applied after the core.
//!
//! These work on bar heights in display units (cells, or eighths of a cell), like cava, so
//! the visual result depends on the scale you pass them at.

/// How stereo input becomes a single row of bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MonoMix {
   /// `(left + right) / 2`.
   #[default]
   Average,
   /// Left channel only.
   Left,
   /// Right channel only.
   Right,
}

/// cava's "monstercat" smoothing: every bar pulls its neighbours up to at least
/// `bar / (strength * 1.5)^distance`. `strength <= 0` does nothing.
pub fn monstercat(bars: &mut [f32], strength: f64) {
   if strength <= 0.0 {
      return;
   }
   let base = strength * 1.5;
   let len = bars.len();
   for z in 0..len {
      for m in (0..z).rev() {
         let de = (z - m) as i32;
         bars[m] = (bars[z] as f64 / base.powf(de as f64)).max(bars[m] as f64) as f32;
      }
      for m in z + 1..len {
         let de = (m - z) as i32;
         bars[m] = (bars[z] as f64 / base.powf(de as f64)).max(bars[m] as f64) as f32;
      }
   }
}

/// cava's "waves" smoothing: scale by 1/1.25, then spread every bar to its neighbours with a
/// parabolic falloff. `height` is the drawable height, used for cava's tall-screen normalizer.
pub fn waves(bars: &mut [f32], height: u32) {
   let normalizer: f32 = if height > 1000 { (height as f64 / 912.76) as f32 } else { 1.0 };
   let len = bars.len();
   for z in 0..len {
      bars[z] = (bars[z] as f64 / 1.25) as f32;
      for m in (0..z).rev() {
         let de = (z - m) as f64;
         bars[m] = (bars[z] as f64 - normalizer as f64 * de * de).max(bars[m] as f64) as f32;
      }
      for m in z + 1..len {
         let de = (m - z) as f64;
         bars[m] = (bars[z] as f64 - normalizer as f64 * de * de).max(bars[m] as f64) as f32;
      }
   }
}

/// Mix stereo bars into one row, writing `out[n]` from `left[n]` / `right[n]`.
pub fn mix_mono(left: &[f32], right: &[f32], mode: MonoMix, out: &mut [f32]) {
   for ((o, &l), &r) in out.iter_mut().zip(left).zip(right) {
      *o = match mode {
         MonoMix::Average => (l + r) / 2.0,
         MonoMix::Left => l,
         MonoMix::Right => r,
      };
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn monstercat_spreads_peak() {
      let mut b = [0.0, 0.0, 9.0, 0.0, 0.0];
      monstercat(&mut b, 2.0);
      assert_eq!(b, [1.0, 3.0, 9.0, 3.0, 1.0]);
      let mut same = [1.0, 2.0];
      monstercat(&mut same, 0.0);
      assert_eq!(same, [1.0, 2.0]);
   }

   #[test]
   fn waves_parabola() {
      let mut b = [0.0, 0.0, 10.0, 0.0, 0.0];
      waves(&mut b, 100);
      assert_eq!(b[2], 8.0);
      assert_eq!(b[1], 7.0);
      assert_eq!(b[0], 4.0);
   }

   #[test]
   fn mono_mix_modes() {
      let mut o = [0.0; 2];
      mix_mono(&[1.0, 2.0], &[3.0, 4.0], MonoMix::Average, &mut o);
      assert_eq!(o, [2.0, 3.0]);
      mix_mono(&[1.0, 2.0], &[3.0, 4.0], MonoMix::Right, &mut o);
      assert_eq!(o, [3.0, 4.0]);
   }
}
