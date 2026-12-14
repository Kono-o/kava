//! Drawing. Rendering is a pure function of the scene, so it runs in katatui's `render(&self)`.

mod canvas;
mod cells;
mod dotted;
pub mod overlay;

use katatui::ToColor;
use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::layout::Rect;
use katatui::ratatui::style::{Color, Modifier, Style};
use kolor::RGB;

use crate::geometry::Geometry;
use crate::settings::{ColorMode, Direction, Look, Settings, Shape};

pub use overlay::OverlayItem;

/// Everything a frame needs.
pub struct Scene<'a> {
   pub settings: &'a Settings,
   pub look: &'a Look,
   pub geo: &'a Geometry,
   pub values: &'a [f32],
   pub peaks: &'a [f32],
   /// Per-bar colors from the `bar_color` hook.
   pub bar_colors: &'a [Option<RGB>],
   /// Mono waveform, oldest first, for `scope`.
   pub wave: &'a [f32],
   pub time: f64,
}

/// Which way one side of a bar grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grow {
   Up,
   Down,
   Left,
   Right,
}

impl Grow {
   pub fn sides(dir: Direction) -> &'static [Grow] {
      match dir {
         Direction::Up => &[Grow::Up],
         Direction::Down => &[Grow::Down],
         Direction::Left => &[Grow::Left],
         Direction::Right => &[Grow::Right],
         Direction::Center => &[Grow::Up, Grow::Down],
         Direction::CenterSideways => &[Grow::Left, Grow::Right],
      }
   }
}

impl Scene<'_> {
   /// Color for `bar` at `along` (0 at the base, 1 at full height) with value `value`.
   pub fn color(&self, bar: usize, along: f32, value: f32) -> RGB {
      if let Some(Some(c)) = self.bar_colors.get(bar) {
         return *c;
      }
      let pal = &self.look.palette;
      let n = self.values.len().max(1);
      let main = if n == 1 { 0.5 } else { bar as f32 / (n - 1) as f32 };
      match self.settings.style.color_mode {
         ColorMode::Vertical => pal.at(along),
         ColorMode::Horizontal => pal.at(main),
         ColorMode::Value => pal.at(value),
         ColorMode::Solid => pal.first(),
         ColorMode::Cycle => pal.cyclic(main + (self.time * self.settings.style.cycle_speed) as f32),
      }
   }

   pub fn background(&self) -> Color {
      self.look.background.map_or(Color::Reset, |c| c.to_color())
   }

   /// Base style for a lit cell.
   pub fn style(&self, fg: RGB) -> Style {
      let s = Style::new().fg(fg.to_color()).bg(self.background());
      if self.settings.style.bold { s.add_modifier(Modifier::BOLD) } else { s }
   }

   /// `(x, y)` in units relative to the area for main position `m`, value position `k`.
   pub fn place(&self, g: Grow, m: u32, k: u32) -> Option<(u32, u32)> {
      let geo = self.geo;
      let horizontal = geo.direction.horizontal();
      let full = if horizontal { geo.area.height as u32 * geo.scale.1 } else { geo.area.width as u32 * geo.scale.0 };
      let center = matches!(geo.direction, Direction::Center | Direction::CenterSideways);
      if k >= geo.value_len {
         return None;
      }
      let v = match g {
         Grow::Up | Grow::Left => (if center { geo.value_len } else { full }).checked_sub(1 + k)?,
         Grow::Down | Grow::Right => (if center { full - geo.value_len } else { 0 }) + k,
      };
      Some(if horizontal { (m, v) } else { (v, m) })
   }
}

/// Draw the visualization (not the overlay).
pub fn draw(buf: &mut Buffer, screen: Rect, scene: &Scene) {
   if let Some(bg) = scene.look.background {
      buf.set_style(screen, Style::new().bg(bg.to_color()));
   }
   let area = scene.geo.area.intersection(screen);
   if area.is_empty() {
      return;
   }
   match scene.settings.style.shape {
      Shape::Bars | Shape::Blocks | Shape::Chars | Shape::Dots => cells::draw(buf, scene),
      Shape::Braille | Shape::Line | Shape::Area | Shape::Scope | Shape::Radial => dotted::draw(buf, scene),
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::settings::Settings;

   /// Render `values` for a settings tweak and return the screen as text.
   pub(crate) fn screen(w: u16, h: u16, values: &[f32], f: impl FnOnce(&mut Settings)) -> Vec<String> {
      let mut s = Settings::default();
      f(&mut s);
      let look = s.compile().unwrap();
      let rect = Rect::new(0, 0, w, h);
      let stereo = values.len().is_multiple_of(2) && s.analysis.channels == crate::settings::ChannelMode::Stereo;
      let geo = Geometry::new(&s, rect, stereo, 1000);
      let mut vals = values.to_vec();
      vals.resize(geo.bars, 0.0);
      let wave: Vec<f32> = (0..256).map(|i| (i as f32 / 10.0).sin() * 0.8).collect();
      let scene = Scene {
         settings: &s,
         look: &look,
         geo: &geo,
         values: &vals,
         peaks: &vals,
         bar_colors: &[],
         wave: &wave,
         time: 0.0,
      };
      let mut buf = Buffer::empty(rect);
      draw(&mut buf, rect, &scene);
      (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().chars().next().unwrap_or(' ')).collect()).collect()
   }

   #[test]
   fn bars_up_with_eighths() {
      let rows = screen(5, 4, &[1.0, 0.5], |s| {
         s.layout.bar_width = 1;
         s.layout.spacing = 1;
         s.layout.align = crate::settings::Align::Start;
      });
      // mirror: [left0, right0] = [1.0, 0.5]
      assert_eq!(rows[0].chars().next(), Some('█'));
      assert_eq!(rows[3].chars().nth(2), Some('█'));
      assert_eq!(rows[1].chars().nth(2), Some(' '));
   }

   #[test]
   fn every_shape_and_direction_renders_in_bounds() {
      let values: Vec<f32> = (0..64).map(|i| i as f32 / 63.0).collect();
      for shape in Shape::ALL {
         for dir in Direction::ALL {
            for (w, h) in [(40, 12), (1, 1), (3, 2), (0, 5)] {
               let rows = screen(w, h, &values, |s| {
                  s.style.shape = shape;
                  s.layout.direction = dir;
                  s.style.peaks.enabled = true;
               });
               assert_eq!(rows.len(), h as usize);
               if w >= 40 && shape != Shape::Dots {
                  let lit = rows.iter().flat_map(|r| r.chars()).filter(|c| *c != ' ').count();
                  assert!(lit > 0, "{shape:?} {dir:?} drew nothing:\n{}", rows.join("\n"));
               }
            }
         }
      }
   }
}
