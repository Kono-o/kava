//! Cell-resolution shapes: bars (with eighth blocks), blocks, chars and dots.

use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::style::{Modifier, Style};

use super::{Grow, Scene};
use crate::settings::Shape;

const LOWER: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const LEFT: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

/// Glyph and inversion for `eighths` (1..=7) of a cell growing in `g`.
fn partial(g: Grow, eighths: usize) -> (char, bool) {
   match g {
      Grow::Up => (LOWER[eighths], false),
      Grow::Down => (LOWER[8 - eighths], true),
      Grow::Right => (LEFT[eighths], false),
      Grow::Left => (LEFT[8 - eighths], true),
   }
}

fn peak_glyph(scene: &Scene, g: Grow) -> char {
   scene.settings.style.peaks.glyph.chars().next().unwrap_or(match g {
      Grow::Up => '▔',
      Grow::Down => '▁',
      Grow::Left => '▕',
      Grow::Right => '▏',
   })
}

pub fn draw(buf: &mut Buffer, scene: &Scene) {
   let geo = scene.geo;
   let len = geo.value_len;
   if len == 0 {
      return;
   }
   let style = &scene.settings.style;
   let ramp: Vec<char> = style.chars.ramp.chars().collect();
   let blocks_glyph = style.blocks.glyph.chars().next().unwrap_or('█');
   let dot_glyph = style.dots.glyph.chars().next().unwrap_or('●');
   let stem_glyph = style.dots.stem.chars().next();
   let seg = style.blocks.size.max(1) as u32;
   let period = seg + style.blocks.gap as u32;

   let mut put = |m: u32, k: u32, g: Grow, ch: char, st: Style| {
      if let Some((x, y)) = scene.place(g, m, k)
         && let Some(cell) = buf.cell_mut((geo.area.x + x as u16, geo.area.y + y as u16))
      {
         cell.set_char(ch).set_style(st);
      }
   };

   for (bar, (&(start, width), &value)) in geo.lanes.iter().zip(scene.values).enumerate() {
      let along = |k: u32| (k as f32 + 0.5) / len as f32;
      let lit = |k: u32| scene.style(scene.color(bar, along(k), value));
      for &g in Grow::sides(geo.direction) {
         for m in start..start + width {
            match style.shape {
               Shape::Bars => {
                  let eighths = (value * len as f32 * 8.0).round() as u32;
                  let (full, rem) = (eighths / 8, (eighths % 8) as usize);
                  for k in 0..full.min(len) {
                     put(m, k, g, '█', lit(k));
                  }
                  if rem > 0 && full < len {
                     let (ch, inv) = partial(g, rem);
                     let st = if inv { lit(full).add_modifier(Modifier::REVERSED) } else { lit(full) };
                     put(m, full, g, ch, st);
                  }
               }
               Shape::Blocks => {
                  let cells = (value * len as f32).round() as u32;
                  for k in (0..cells.min(len)).filter(|k| k % period < seg) {
                     put(m, k, g, blocks_glyph, lit(k));
                  }
               }
               Shape::Chars => {
                  let exact = value * len as f32;
                  let full = exact.floor() as u32;
                  let last = ramp.last().copied().unwrap_or('#');
                  for k in 0..full.min(len) {
                     put(m, k, g, last, lit(k));
                  }
                  let frac = exact - full as f32;
                  if full < len && ramp.len() > 1 {
                     let i = (frac * (ramp.len() - 1) as f32).round() as usize;
                     if i > 0 {
                        put(m, full, g, ramp[i], lit(full));
                     }
                  }
               }
               Shape::Dots => {
                  if value > 0.0 {
                     let top = ((value * len as f32).ceil() as u32).clamp(1, len) - 1;
                     if let Some(stem) = stem_glyph {
                        for k in 0..top {
                           put(m, k, g, stem, lit(k).add_modifier(Modifier::DIM));
                        }
                     }
                     put(m, top, g, dot_glyph, lit(top));
                  }
               }
               _ => {}
            }
         }

         if style.peaks.enabled
            && let Some(&peak) = scene.peaks.get(bar)
            && peak > 0.0
         {
            let k = ((peak * len as f32).floor() as u32).min(len - 1);
            let top = (value * len as f32).ceil() as u32;
            if k >= top {
               let color = scene.look.peak_color.unwrap_or_else(|| scene.color(bar, along(k), peak));
               let glyph = peak_glyph(scene, g);
               for m in start..start + width {
                  put(m, k, g, glyph, scene.style(color));
               }
            }
         }
      }
   }
}
