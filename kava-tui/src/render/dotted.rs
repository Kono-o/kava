//! Braille shapes: braille bars, line, area, scope and radial.

use std::f64::consts::{PI, TAU};

use katatui::ratatui::buffer::Buffer;

use super::canvas::Canvas;
use super::{Grow, Scene};
use crate::settings::{ColorMode, Direction, Shape};

pub fn draw(buf: &mut Buffer, scene: &Scene) {
   let geo = scene.geo;
   let mut canvas = Canvas::new(geo.area.width as u32, geo.area.height as u32);
   match scene.settings.style.shape {
      Shape::Braille => bars(&mut canvas, scene),
      Shape::Line | Shape::Area => line(&mut canvas, scene),
      Shape::Scope => scope(&mut canvas, scene),
      Shape::Radial => radial(&mut canvas, scene),
      _ => {}
   }
   canvas.blit(buf, geo.area, |c| scene.style(c));
}

fn set(canvas: &mut Canvas, scene: &Scene, g: Grow, m: u32, k: u32, color: kolor::RGB) {
   if let Some((x, y)) = scene.place(g, m, k) {
      canvas.set(x as i64, y as i64, color);
   }
}

fn peaks(canvas: &mut Canvas, scene: &Scene) {
   let geo = scene.geo;
   if !scene.settings.style.peaks.enabled || geo.value_len == 0 {
      return;
   }
   for (bar, (&(start, width), &peak)) in geo.lanes.iter().zip(scene.peaks).enumerate() {
      if peak <= 0.0 {
         continue;
      }
      let k = ((peak * geo.value_len as f32) as u32).min(geo.value_len - 1);
      let color = scene.look.peak_color.unwrap_or_else(|| scene.color(bar, peak, peak));
      for &g in Grow::sides(geo.direction) {
         for m in start..start + width {
            set(canvas, scene, g, m, k, color);
         }
      }
   }
}

fn bars(canvas: &mut Canvas, scene: &Scene) {
   let geo = scene.geo;
   let len = geo.value_len;
   for (bar, (&(start, width), &value)) in geo.lanes.iter().zip(scene.values).enumerate() {
      let top = (value * len as f32).round() as u32;
      for &g in Grow::sides(geo.direction) {
         for m in start..start + width {
            for k in 0..top.min(len) {
               let along = (k as f32 + 0.5) / len as f32;
               set(canvas, scene, g, m, k, scene.color(bar, along, value));
            }
         }
      }
   }
   peaks(canvas, scene);
}

/// Bar heights (in dots) interpolated across every main-axis dot.
fn profile(scene: &Scene) -> Vec<(f32, usize)> {
   let geo = scene.geo;
   let centers: Vec<(f32, f32)> = geo
      .lanes
      .iter()
      .zip(scene.values)
      .map(|(&(s, w), &v)| (s as f32 + (w as f32 - 1.0) / 2.0, v * geo.value_len as f32))
      .collect();
   (0..geo.main_len)
      .map(|m| {
         let m = m as f32;
         let i = centers.partition_point(|c| c.0 <= m);
         match (i.checked_sub(1).map(|j| centers[j]), centers.get(i)) {
            (Some(a), Some(b)) => {
               let t = (m - a.0) / (b.0 - a.0).max(1e-6);
               (a.1 + (b.1 - a.1) * t, if t < 0.5 { i - 1 } else { i })
            }
            (Some(a), None) => (a.1, i - 1),
            (None, Some(b)) => (b.1, i),
            (None, None) => (0.0, 0),
         }
      })
      .collect()
}

fn line(canvas: &mut Canvas, scene: &Scene) {
   let geo = scene.geo;
   let len = geo.value_len;
   if len == 0 || geo.lanes.is_empty() {
      return;
   }
   let fill = scene.settings.style.shape == Shape::Area;
   let prof = profile(scene);
   for &g in Grow::sides(geo.direction) {
      let mut prev: Option<(u32, u32, f32, usize)> = None;
      for (m, &(h, bar)) in prof.iter().enumerate() {
         let m = m as u32;
         let k = (h.round() as u32).min(len - 1);
         let value = scene.values.get(bar).copied().unwrap_or(0.0);
         if fill {
            for kk in 0..=k {
               if h >= 0.5 || kk == 0 {
                  set(canvas, scene, g, m, kk, scene.color(bar, (kk as f32 + 0.5) / len as f32, value));
               }
            }
         }
         // connect to the previous column so steep slopes stay continuous
         let (lo, hi) = match prev {
            Some((_, pk, ..)) => (pk.min(k), pk.max(k)),
            None => (k, k),
         };
         for kk in lo..=hi {
            set(canvas, scene, g, m, kk, scene.color(bar, (kk as f32 + 0.5) / len as f32, value));
         }
         prev = Some((m, k, h, bar));
      }
   }
   peaks(canvas, scene);
}

fn scope(canvas: &mut Canvas, scene: &Scene) {
   let geo = scene.geo;
   let horizontal = geo.direction.horizontal();
   let (dw, dh) = canvas.dots();
   let (main, axis) = if horizontal { (dw, dh) } else { (dh, dw) };
   if main == 0 || axis == 0 || scene.wave.is_empty() {
      return;
   }
   let opts = &scene.settings.style.scope;
   let flip = matches!(geo.direction, Direction::Down | Direction::Left);
   let mid = (axis as f64 - 1.0) / 2.0;
   let n = scene.wave.len();
   let point = |m: u32| -> (f64, f32) {
      let i = ((m as f64 + 0.5) * n as f64 / main as f64) as usize;
      let s = (scene.wave[i.min(n - 1)] as f64 * opts.gain).clamp(-1.0, 1.0);
      let s = if flip { s } else { -s };
      (mid + s * mid, s.abs() as f32)
   };
   let color = |m: u32, amp: f32| {
      let main_frac = m as f32 / main.max(2) as f32;
      match scene.settings.style.color_mode {
         ColorMode::Horizontal | ColorMode::Cycle => scene.color(((main_frac * scene.values.len() as f32) as usize).min(scene.values.len().saturating_sub(1)), amp, amp),
         _ => scene.color(0, amp, amp),
      }
   };
   let to_xy = |m: f64, v: f64| if horizontal { (m, v) } else { (v, m) };
   let mut prev = point(0);
   for m in 0..main {
      let (v, amp) = point(m);
      let c = color(m, amp);
      if opts.fill {
         canvas.line(to_xy(m as f64, mid), to_xy(m as f64, v), |t| color(m, amp * t));
      }
      canvas.line(to_xy(m.saturating_sub(1) as f64, prev.0), to_xy(m as f64, v), |_| c);
      prev = (v, amp);
   }
}

fn radial(canvas: &mut Canvas, scene: &Scene) {
   let (dw, dh) = canvas.dots();
   let n = scene.values.len();
   if n == 0 || dw < 4 || dh < 4 {
      return;
   }
   let r = &scene.settings.style.radial;
   let (cx, cy) = (dw as f64 / 2.0, dh as f64 / 2.0);
   let outer = cx.min(cy) - 1.0;
   let inner = outer * r.inner.clamp(0.0, 0.95);
   let slot = TAU / n as f64;
   let rot = (r.rotation + r.spin * scene.time).to_radians() - PI / 2.0;
   let rays = ((slot * r.thickness.clamp(0.05, 1.0) * outer).ceil() as usize).max(1);
   let at = |angle: f64, radius: f64| (cx + angle.cos() * radius, cy + angle.sin() * radius);

   if r.circle && inner >= 1.0 {
      let steps = (TAU * inner).ceil() as usize * 2;
      let color = scene.look.palette.first();
      for i in 0..steps {
         let (x, y) = at(TAU * i as f64 / steps as f64, inner);
         canvas.set(x.round() as i64, y.round() as i64, color);
      }
   }
   for (bar, &value) in scene.values.iter().enumerate() {
      let base = rot + slot * (bar as f64 + 0.5);
      let len = (outer - inner) * value as f64;
      if len < 0.5 {
         continue;
      }
      for ray in 0..rays {
         let off = if rays == 1 { 0.0 } else { (ray as f64 / (rays - 1) as f64 - 0.5) * slot * r.thickness };
         let a = base + off;
         canvas.line(at(a, inner), at(a, inner + len), |t| scene.color(bar, t * value, value));
      }
      if scene.settings.style.peaks.enabled
         && let Some(&peak) = scene.peaks.get(bar)
      {
         let (x, y) = at(base, inner + (outer - inner) * peak as f64);
         let color = scene.look.peak_color.unwrap_or_else(|| scene.color(bar, peak, peak));
         canvas.set(x.round() as i64, y.round() as i64, color);
      }
   }
}
