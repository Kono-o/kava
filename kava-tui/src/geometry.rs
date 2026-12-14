//! Where bars go: the drawable area, the bar count and each bar's lane.

use katatui::ratatui::layout::Rect;

use crate::settings::{Align, Direction, Settings, Shape};

/// Bar lanes along the main axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
   /// Drawable area (after margins).
   pub area: Rect,
   pub direction: Direction,
   pub shape: Shape,
   /// Units per cell along x / y (1 for cell shapes, 2 / 4 for braille).
   pub scale: (u32, u32),
   /// Length of the main axis, in units.
   pub main_len: u32,
   /// Length of the value axis per side, in units (half the axis for center directions).
   pub value_len: u32,
   /// `(start, width)` of each bar along the main axis, in units.
   pub lanes: Vec<(u32, u32)>,
   /// Total bars to analyze for (both channels).
   pub bars: usize,
}

impl Geometry {
   /// `stereo`: bars come in left/right pairs, so the count is even.
   pub fn new(s: &Settings, screen: Rect, stereo: bool, max_per_channel: usize) -> Self {
      let m = &s.layout.margin;
      let area = Rect {
         x: screen.x.saturating_add(m.left),
         y: screen.y.saturating_add(m.top),
         width: screen.width.saturating_sub(m.left.saturating_add(m.right)),
         height: screen.height.saturating_sub(m.top.saturating_add(m.bottom)),
      };
      let shape = s.style.shape;
      let direction = s.layout.direction;
      let scale = if shape.dotted() { (2, 4) } else { (1, 1) };
      let (w, h) = (area.width as u32 * scale.0, area.height as u32 * scale.1);
      let (main_len, value_axis) = if direction.horizontal() { (w, h) } else { (h, w) };
      let value_len = match direction {
         Direction::Center | Direction::CenterSideways => value_axis / 2,
         _ => value_axis,
      };
      let channels = if stereo { 2 } else { 1 };
      let max_total = max_per_channel.max(1) * channels;
      let even = |n: usize| if stereo { (n / 2 * 2).max(2) } else { n.max(1) };

      let mut geo = Self { area, direction, shape, scale, main_len, value_len, lanes: Vec::new(), bars: 0 };
      match shape {
         Shape::Scope => {
            geo.bars = channels;
            return geo;
         }
         Shape::Radial => {
            let n = if s.analysis.bars > 0 { s.analysis.bars } else { s.style.radial.bars };
            geo.bars = even(n.min(max_total));
            return geo;
         }
         _ => {}
      }
      if main_len == 0 {
         geo.bars = even(1);
         return geo;
      }

      let spacing = s.layout.spacing as u32;
      let (n, width) = if s.analysis.bars > 0 {
         let n = even(s.analysis.bars.min(max_total)).min(main_len as usize).max(1);
         let width = (main_len.saturating_sub(spacing * (n as u32 - 1)) / n as u32).max(1);
         (n, width)
      } else {
         let width = (s.layout.bar_width as u32).max(1);
         let n = ((main_len + spacing) / (width + spacing)) as usize;
         (even(n.min(max_total)), width)
      };
      // Narrow screens: shrink the spacing, then the count, until it fits.
      let mut spacing = spacing;
      let used = |n: usize, width: u32, spacing: u32| n as u32 * width + (n as u32).saturating_sub(1) * spacing;
      while spacing > 0 && used(n, width, spacing) > main_len {
         spacing -= 1;
      }
      let mut n = n;
      while n > channels && used(n, width, spacing) > main_len {
         n = even(n - channels);
      }

      let mut widths = vec![width; n];
      let mut total = used(n, width, spacing);
      if s.layout.fill && total < main_len {
         // hand out the leftover one unit at a time, spread evenly
         let extra = main_len - total;
         for k in 0..extra {
            let i = ((k as u64 * n as u64 + n as u64 / 2) / extra as u64) as usize % n;
            widths[i] += 1;
         }
         total = main_len;
      }
      let free = main_len.saturating_sub(total);
      let mut at = match s.layout.align {
         Align::Start => 0,
         Align::Center => free / 2,
         Align::End => free,
      };
      geo.lanes = widths
         .iter()
         .map(|&w| {
            let lane = (at, w);
            at += w + spacing;
            lane
         })
         .collect();
      geo.bars = n;
      geo
   }

   /// Bars per analyzer channel.
   pub fn per_channel(&self, stereo: bool) -> usize {
      if stereo { (self.bars / 2).max(1) } else { self.bars.max(1) }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn settings(f: impl FnOnce(&mut Settings)) -> Settings {
      let mut s = Settings::default();
      f(&mut s);
      s
   }

   #[test]
   fn auto_count_fits_and_centers() {
      let s = settings(|_| {});
      let g = Geometry::new(&s, Rect::new(0, 0, 80, 24), true, 1000);
      assert_eq!(g.bars, 26); // (80 + 1) / 3 = 27 -> even
      let last = g.lanes.last().unwrap();
      assert!(last.0 + last.1 <= 80);
      assert_eq!(g.lanes[0].0, (80 - (26 * 2 + 25)) / 2);
   }

   #[test]
   fn explicit_bars_fill_and_tiny_screens() {
      let s = settings(|s| {
         s.analysis.bars = 10;
         s.layout.fill = true;
         s.layout.direction = Direction::Right;
      });
      let g = Geometry::new(&s, Rect::new(0, 0, 40, 33), true, 1000);
      assert_eq!(g.bars, 10);
      assert_eq!(g.lanes.iter().map(|l| l.1).sum::<u32>() + 9, 33);
      let g = Geometry::new(&s, Rect::new(0, 0, 3, 3), true, 1000);
      assert!(g.bars >= 2 && g.lanes.iter().all(|l| l.0 + l.1 <= 3 || g.bars == 2));
      let g = Geometry::new(&s, Rect::new(0, 0, 0, 0), true, 1000);
      assert_eq!(g.bars, 2);
   }

   #[test]
   fn braille_units_and_margins() {
      let s = settings(|s| {
         s.style.shape = Shape::Line;
         s.layout.bar_width = 1;
         s.layout.spacing = 0;
         s.layout.margin.left = 5;
         s.layout.direction = Direction::Center;
      });
      let g = Geometry::new(&s, Rect::new(0, 0, 45, 10), false, 1000);
      assert_eq!(g.area.x, 5);
      assert_eq!(g.main_len, 80);
      assert_eq!(g.value_len, 20);
      assert_eq!(g.bars, 80);
   }
}
