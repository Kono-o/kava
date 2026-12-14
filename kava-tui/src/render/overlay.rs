//! Text drawn over the visualization: built-in widgets and Lua `overlay` items.

use katatui::ToColor;
use katatui::ratatui::buffer::Buffer;
use katatui::ratatui::layout::Rect;
use katatui::ratatui::style::{Modifier, Style};
use kolor::RGB;
use unicode_width::UnicodeWidthStr;

use crate::settings::Anchor;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverlayItem {
   pub text: String,
   pub anchor: Anchor,
   /// Offset from the anchor, in cells.
   pub x: i32,
   pub y: i32,
   pub fg: Option<RGB>,
   pub bg: Option<RGB>,
   pub bold: bool,
   pub italic: bool,
   pub dim: bool,
}

pub fn draw(buf: &mut Buffer, screen: Rect, items: &[OverlayItem]) {
   // Items at the same anchor stack instead of overlapping.
   let mut stacked = [0i32; 9];
   for item in items {
      let lines: Vec<&str> = item.text.lines().collect();
      let w = lines.iter().map(|l| l.width()).max().unwrap_or(0) as i32;
      let h = lines.len() as i32;
      if w == 0 || screen.is_empty() {
         continue;
      }
      let (sw, sh) = (screen.width as i32, screen.height as i32);
      let slot = item.anchor as usize;
      let (ax, ay) = match item.anchor {
         Anchor::TopLeft => (0, 0),
         Anchor::Top => ((sw - w) / 2, 0),
         Anchor::TopRight => (sw - w, 0),
         Anchor::Left => (0, (sh - h) / 2),
         Anchor::Center => ((sw - w) / 2, (sh - h) / 2),
         Anchor::Right => (sw - w, (sh - h) / 2),
         Anchor::BottomLeft => (0, sh - h),
         Anchor::Bottom => ((sw - w) / 2, sh - h),
         Anchor::BottomRight => (sw - w, sh - h),
      };
      let grows_up = matches!(item.anchor, Anchor::BottomLeft | Anchor::Bottom | Anchor::BottomRight);
      let shift = if grows_up { -stacked[slot] } else { stacked[slot] };
      stacked[slot] += h;

      let mut style = Style::new();
      if let Some(fg) = item.fg {
         style = style.fg(fg.to_color());
      }
      if let Some(bg) = item.bg {
         style = style.bg(bg.to_color());
      }
      for (on, m) in [(item.bold, Modifier::BOLD), (item.italic, Modifier::ITALIC), (item.dim, Modifier::DIM)] {
         if on {
            style = style.add_modifier(m);
         }
      }
      for (i, line) in lines.iter().enumerate() {
         let x = ax + item.x;
         let y = ay + item.y + shift + i as i32;
         if y < 0 || y >= sh || x >= sw {
            continue;
         }
         // clip on the left by skipping columns
         let (x, text) = if x < 0 { (0, skip_cols(line, (-x) as usize)) } else { (x, *line) };
         buf.set_stringn(screen.x + x as u16, screen.y + y as u16, text, (sw - x) as usize, style);
      }
   }
}

fn skip_cols(s: &str, cols: usize) -> &str {
   let mut used = 0;
   for (i, ch) in s.char_indices() {
      if used >= cols {
         return &s[i..];
      }
      used += unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
   }
   ""
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn anchors_stack_and_clip() {
      let screen = Rect::new(0, 0, 10, 3);
      let mut buf = Buffer::empty(screen);
      let item = |text: &str, anchor, x| OverlayItem { text: text.into(), anchor, x, ..Default::default() };
      draw(
         &mut buf,
         screen,
         &[
            item("way too long text", Anchor::Center, 0),
            item("ab", Anchor::BottomRight, 0),
            item("cd", Anchor::BottomRight, 0),
            item("xyz", Anchor::TopLeft, -1),
         ],
      );
      assert_eq!(buf[(8, 2)].symbol(), "a");
      assert_eq!(buf[(8, 1)].symbol(), "c");
      assert_eq!(buf[(0, 0)].symbol(), "y");
      assert_eq!(buf[(0, 1)].symbol(), " "); // "way" clipped off the left
      assert_eq!(buf[(1, 1)].symbol(), "t");
   }
}
