use std::f64::consts::TAU;
use std::thread;
use std::time::{Duration, Instant};

use crate::{AudioSource, Backend, ChannelCount, SourceError};

/// Generated, real-time paced audio: a kick, a bass line, chords and hi-hats at 120 BPM.
/// Useful for demos, screenshots and tests without a sound server.
#[derive(Debug)]
pub struct SyntheticSource {
   rate: u32,
   channels: ChannelCount,
   started: Instant,
   produced: u64,
   noise: u32,
}

impl SyntheticSource {
   /// A generator at `rate` Hz.
   pub fn new(rate: u32, channels: ChannelCount) -> Self {
      Self { rate: rate.max(8_000), channels, started: Instant::now(), produced: 0, noise: 0x1234_5678 }
   }

   fn sample(&mut self, frame: u64) -> (f32, f32) {
      let t = frame as f64 / self.rate as f64;
      let beat = t * 2.0; // 120 BPM
      let phase = beat.fract();
      let bar = (beat / 4.0) as u64;
      // kick: pitch-swept sine with exponential decay
      let kick = (TAU * (50.0 + 120.0 * (-phase * 30.0).exp()) * phase / 2.0).sin() * (-phase * 9.0).exp();
      // bass: root per bar
      let roots = [55.0, 43.65, 65.41, 49.0];
      let root = roots[(bar % 4) as usize];
      let bass = (TAU * root * t).sin() * 0.35 * (1.0 - (beat * 2.0).fract() * 0.6);
      // chords: minor triad two octaves up, slow tremolo
      let chord: f64 = [1.0, 1.189, 1.498].iter().map(|m| (TAU * root * 4.0 * m * t).sin()).sum::<f64>()
         * 0.08
         * (0.6 + 0.4 * (TAU * 0.25 * t).sin());
      // hats: noise bursts on off-beats
      self.noise ^= self.noise << 13;
      self.noise ^= self.noise >> 17;
      self.noise ^= self.noise << 5;
      let white = self.noise as f64 / u32::MAX as f64 * 2.0 - 1.0;
      let off = (phase - 0.5).rem_euclid(1.0);
      let hat = white * 0.18 * (-off * 40.0).exp();
      // sweep: a lead that glides through the spectrum every 8 bars
      let sweep_f = 200.0 * 2f64.powf(5.0 * ((t / 16.0).fract()));
      let lead = (TAU * sweep_f * t).sin() * 0.06;
      let mono = kick * 0.55 + bass + chord + lead;
      let pan = 0.5 + 0.4 * (TAU * 0.1 * t).sin();
      let l = (mono + hat * (1.0 - pan)) * 0.8;
      let r = (mono + hat * pan) * 0.8;
      (l.clamp(-1.0, 1.0) as f32, r.clamp(-1.0, 1.0) as f32)
   }
}

impl AudioSource for SyntheticSource {
   fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
      let ch = self.channels.count();
      // Deliver what real time allows, in ~10 ms chunks like a sound card would.
      let chunk = (self.rate as u64 / 100).max(1);
      let due = (self.started.elapsed().as_secs_f64() * self.rate as f64) as u64;
      if due < self.produced + chunk {
         let wait = (self.produced + chunk - due) as f64 / self.rate as f64;
         thread::sleep(Duration::from_secs_f64(wait).min(crate::READ_TIMEOUT));
      }
      let due = (self.started.elapsed().as_secs_f64() * self.rate as f64) as u64;
      // Never fall more than a second behind (e.g. after a suspended process).
      if due > self.produced + self.rate as u64 {
         self.produced = due - chunk;
      }
      let frames = (due.saturating_sub(self.produced)).min((buf.len() / ch) as u64);
      for i in 0..frames {
         let (l, r) = self.sample(self.produced + i);
         let at = i as usize * ch;
         if ch == 2 {
            buf[at] = l;
            buf[at + 1] = r;
         } else {
            buf[at] = (l + r) / 2.0;
         }
      }
      self.produced += frames;
      Ok(frames as usize * ch)
   }

   fn sample_rate(&self) -> u32 {
      self.rate
   }

   fn channels(&self) -> ChannelCount {
      self.channels
   }

   fn description(&self) -> &str {
      "synthetic: built-in demo signal"
   }

   fn backend(&self) -> Backend {
      Backend::Synthetic
   }
}
