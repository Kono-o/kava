//! From analyzer output to the row of bar values the renderer draws.

use kava::filters::{self, MonoMix};
use kava::Frame;

use crate::geometry::Geometry;
use crate::settings::{ChannelMode, Settings, StereoLayout};

/// Which channel a bar shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
   Left,
   Right,
   Mono,
}

impl Channel {
   pub fn name(self) -> &'static str {
      match self {
         Self::Left => "left",
         Self::Right => "right",
         Self::Mono => "mono",
      }
   }
}

/// Loudness summaries, for hooks and the `kava.*` API.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
   pub energy: f32,
   pub bass: f32,
   pub mid: f32,
   pub treble: f32,
   pub beat: bool,
   pub silent: bool,
   bass_avg: f32,
   since_beat: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Pipeline {
   /// One value per bar, `0..=1`, in screen order.
   pub values: Vec<f32>,
   pub peaks: Vec<f32>,
   pub channels: Vec<Channel>,
   /// Center frequency of each bar (Hz).
   pub freqs: Vec<f32>,
   pub stats: Stats,
   hold: Vec<f64>,
   fall: Vec<f64>,
   left: Vec<f32>,
   right: Vec<f32>,
}

impl Pipeline {
   /// Whether the analyzer should run in stereo for these settings.
   pub fn wants_stereo(s: &Settings) -> bool {
      s.analysis.channels == ChannelMode::Stereo && s.audio.channels == 2
   }

   /// Turn an analyzer frame into screen-ordered bar values.
   pub fn arrange(&mut self, frame: &Frame, edges: &[f32], s: &Settings, geo: &Geometry) {
      let per = frame.per_channel();
      let gain = s.analysis.sensitivity as f32;
      let scaled = |v: &[f32], out: &mut Vec<f32>| {
         out.clear();
         out.extend(v.iter().map(|&x| (x * gain).clamp(0.0, 1.0)));
      };
      let stereo_frame = frame.right().is_some();
      let stereo = stereo_frame && s.analysis.channels == ChannelMode::Stereo;
      let left = frame.left();
      let right = frame.right().unwrap_or(left);
      if stereo || !stereo_frame {
         scaled(left, &mut self.left);
         scaled(right, &mut self.right);
      } else {
         let mode = match s.analysis.channels {
            ChannelMode::Left => MonoMix::Left,
            ChannelMode::Right => MonoMix::Right,
            _ => MonoMix::Average,
         };
         let mut mixed = vec![0.0; per];
         filters::mix_mono(left, right, mode, &mut mixed);
         scaled(&mixed, &mut self.left);
      }

      // cava's smoothing filters work in screen units
      let height = (geo.value_len.max(1) * if geo.shape.dotted() { 1 } else { 8 }) as f32;
      let smooth = |v: &mut Vec<f32>| {
         if !s.analysis.waves && s.analysis.monstercat <= 0.0 {
            return;
         }
         v.iter_mut().for_each(|x| *x *= height);
         if s.analysis.waves {
            filters::waves(v, height as u32);
         } else {
            filters::monstercat(v, s.analysis.monstercat);
         }
         v.iter_mut().for_each(|x| *x = (*x / height).clamp(0.0, 1.0));
      };
      smooth(&mut self.left);
      if stereo {
         smooth(&mut self.right);
      }

      let center = |i: usize| match (edges.get(i), edges.get(i + 1)) {
         (Some(a), Some(b)) => (a * b).sqrt(),
         (Some(a), None) => *a,
         _ => 0.0,
      };
      self.values.clear();
      self.channels.clear();
      self.freqs.clear();
      if stereo {
         let n = per;
         let mut push = |v: f32, ch: Channel, band: usize| {
            self.values.push(v);
            self.channels.push(ch);
            self.freqs.push(center(band));
         };
         match s.layout.stereo {
            StereoLayout::Mirror => {
               (0..n).rev().for_each(|i| push(self.left[i], Channel::Left, i));
               (0..n).for_each(|i| push(self.right[i], Channel::Right, i));
            }
            StereoLayout::Split => {
               (0..n).for_each(|i| push(self.left[i], Channel::Left, i));
               (0..n).for_each(|i| push(self.right[i], Channel::Right, i));
            }
            StereoLayout::Outside => {
               (0..n).for_each(|i| push(self.left[i], Channel::Left, i));
               (0..n).rev().for_each(|i| push(self.right[i], Channel::Right, i));
            }
         }
      } else {
         for (i, &v) in self.left.iter().enumerate() {
            self.values.push(v);
            self.channels.push(Channel::Mono);
            self.freqs.push(center(i));
         }
      }
      if s.analysis.reverse {
         self.values.reverse();
         self.channels.reverse();
         self.freqs.reverse();
      }
      self.stats.silent = frame.silent;
   }

   /// Make `values` exactly `n` long (after a Lua `bars` hook returned another length).
   pub fn resample(&mut self, n: usize) {
      let len = self.values.len();
      if len == n || n == 0 {
         return;
      }
      if len == 0 {
         self.values = vec![0.0; n];
         self.channels = vec![Channel::Mono; n];
         self.freqs = vec![0.0; n];
         return;
      }
      let pick = |i: usize| ((i as f64 + 0.5) * len as f64 / n as f64) as usize;
      let map = |i: usize| pick(i).min(len - 1);
      let values: Vec<f32> = (0..n).map(|i| self.values[map(i)]).collect();
      let channels = (0..n).map(|i| self.channels.get(map(i)).copied().unwrap_or(Channel::Mono)).collect();
      let freqs = (0..n).map(|i| self.freqs.get(map(i)).copied().unwrap_or(0.0)).collect();
      self.values = values;
      self.channels = channels;
      self.freqs = freqs;
   }

   /// Clamp values (a Lua hook may return anything) and move the peak caps.
   pub fn finish(&mut self, s: &Settings, dt: f64) {
      let n = self.values.len();
      for v in &mut self.values {
         *v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
      }
      if self.peaks.len() != n {
         self.peaks = self.values.clone();
         self.hold = vec![s.style.peaks.hold; n];
         self.fall = vec![0.0; n];
      }
      let p = &s.style.peaks;
      for i in 0..n {
         let v = self.values[i];
         if v >= self.peaks[i] {
            self.peaks[i] = v;
            self.hold[i] = p.hold;
            self.fall[i] = 0.0;
         } else if self.hold[i] > 0.0 {
            self.hold[i] -= dt;
         } else {
            self.fall[i] += p.gravity * dt;
            self.peaks[i] = ((self.peaks[i] as f64 - self.fall[i] * dt) as f32).max(v);
         }
      }
   }

   /// Loudness summaries and beat detection, from the analyzed values.
   pub fn measure(&mut self, dt: f64) {
      let n = self.values.len();
      let mean = |f: &dyn Fn(f32) -> bool| {
         let (sum, count) = self
            .values
            .iter()
            .zip(&self.freqs)
            .filter(|(_, fr)| f(**fr))
            .fold((0.0, 0), |(s, c), (v, _)| (s + v, c + 1));
         if count == 0 { 0.0 } else { sum / count as f32 }
      };
      let (bass, mid, treble) = (mean(&|f| f < 250.0), mean(&|f| (250.0..4000.0).contains(&f)), mean(&|f| f >= 4000.0));
      let st = &mut self.stats;
      st.energy = if n == 0 { 0.0 } else { self.values.iter().sum::<f32>() / n as f32 };
      (st.bass, st.mid, st.treble) = (bass, mid, treble);
      // beat: bass well above its recent average
      let k = (dt * 3.0).min(1.0) as f32;
      st.bass_avg += (st.bass - st.bass_avg) * k;
      st.since_beat += dt;
      st.beat = st.bass > 0.2 && st.bass > st.bass_avg * 1.3 && st.since_beat > 0.18;
      if st.beat {
         st.since_beat = 0.0;
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use kava::ChannelCount;
   use katatui::ratatui::layout::Rect;

   fn frame(left: &[f32], right: &[f32]) -> Frame {
      Frame { bars: [left, right].concat(), channels: ChannelCount::Stereo, silent: false, sensitivity: 1.0 }
   }

   #[test]
   fn stereo_layouts_and_mono() {
      let mut s = Settings::default();
      let geo = Geometry::new(&s, Rect::new(0, 0, 20, 10), true, 100);
      let f = frame(&[0.1, 0.2], &[0.3, 0.4]);
      let edges = [50.0, 100.0, 200.0];
      let mut p = Pipeline::default();
      p.arrange(&f, &edges, &s, &geo);
      assert_eq!(p.values, [0.2, 0.1, 0.3, 0.4]);
      assert_eq!(p.channels[0], Channel::Left);
      s.layout.stereo = StereoLayout::Outside;
      p.arrange(&f, &edges, &s, &geo);
      assert_eq!(p.values, [0.1, 0.2, 0.4, 0.3]);
      s.analysis.channels = ChannelMode::Right;
      s.analysis.reverse = true;
      p.arrange(&f, &edges, &s, &geo);
      assert_eq!(p.values, [0.4, 0.3]);
      assert!((p.freqs[1] - (50.0f32 * 100.0).sqrt()).abs() < 1e-3);
   }

   #[test]
   fn peaks_hold_then_fall() {
      let s = Settings { style: crate::settings::Style { peaks: crate::settings::Peaks { hold: 0.1, gravity: 10.0, ..Default::default() }, ..Default::default() }, ..Default::default() };
      let mut p = Pipeline { values: vec![1.0], ..Default::default() };
      p.finish(&s, 0.016);
      p.values = vec![0.0];
      p.finish(&s, 0.05);
      assert_eq!(p.peaks[0], 1.0);
      for _ in 0..30 {
         p.values = vec![0.0];
         p.finish(&s, 0.05);
      }
      assert_eq!(p.peaks[0], 0.0);
   }

   #[test]
   fn resample_and_sanitize() {
      let mut p = Pipeline { values: vec![0.0, 1.0], ..Default::default() };
      p.resample(4);
      assert_eq!(p.values, [0.0, 0.0, 1.0, 1.0]);
      p.values = vec![f32::NAN, 2.0, -1.0, 0.5];
      p.finish(&Settings::default(), 0.016);
      p.measure(0.016);
      assert_eq!(p.values, [0.0, 1.0, 0.0, 0.5]);
   }
}
