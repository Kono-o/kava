//! A braille dot canvas: 2x4 dots per cell, one color per cell.

use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::layout::Rect;
use katatui::ratatui::style::Style;
use kolor::RGB;

const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];

pub struct Canvas {
   w: u32,
   h: u32,
   bits: Vec<u8>,
   colors: Vec<Option<RGB>>,
}

impl Canvas {
   /// A canvas of `w x h` cells.
   pub fn new(w: u32, h: u32) -> Self {
      let n = (w * h) as usize;
      Self { w, h, bits: vec![0; n], colors: vec![None; n] }
   }

   /// Width and height in dots.
   pub fn dots(&self) -> (u32, u32) {
      (self.w * 2, self.h * 4)
   }

   pub fn set(&mut self, x: i64, y: i64, color: RGB) {
      let (dw, dh) = self.dots();
      if x < 0 || y < 0 || x >= dw as i64 || y >= dh as i64 {
         return;
      }
      let (x, y) = (x as u32, y as u32);
      let i = ((y / 4) * self.w + x / 2) as usize;
      self.bits[i] |= BITS[(y % 4) as usize][(x % 2) as usize];
      self.colors[i] = Some(color);
   }

   /// Line from `a` to `b`; `color(t)` gets the position along it, 0..=1.
   pub fn line(&mut self, a: (f64, f64), b: (f64, f64), mut color: impl FnMut(f32) -> RGB) {
      let (dx, dy) = (b.0 - a.0, b.1 - a.1);
      let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as u32;
      for i in 0..=steps {
         let t = i as f64 / steps as f64;
         self.set((a.0 + dx * t).round() as i64, (a.1 + dy * t).round() as i64, color(t as f32));
      }
   }

   /// Copy onto `buf` at `area`; `style` turns a cell color into a style.
   pub fn blit(&self, buf: &mut Buffer, area: Rect, style: impl Fn(RGB) -> Style) {
      for cy in 0..self.h.min(area.height as u32) {
         for cx in 0..self.w.min(area.width as u32) {
            let i = (cy * self.w + cx) as usize;
            let (bits, Some(color)) = (self.bits[i], self.colors[i]) else { continue };
            if bits == 0 {
               continue;
            }
            if let Some(cell) = buf.cell_mut((area.x + cx as u16, area.y + cy as u16)) {
               let ch = char::from_u32(0x2800 + bits as u32).unwrap_or(' ');
               cell.set_char(ch).set_style(style(color));
            }
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn dots_map_to_braille() {
      let mut c = Canvas::new(1, 1);
      c.set(0, 0, RGB::WHITE);
      c.set(1, 3, RGB::WHITE);
      c.set(5, 5, RGB::WHITE); // outside: ignored
      let area = Rect::new(0, 0, 1, 1);
      let mut buf = Buffer::empty(area);
      c.blit(&mut buf, area, |_| Style::new());
      assert_eq!(buf[(0, 0)].symbol(), "\u{2881}");
   }
}
