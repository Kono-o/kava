use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;

use crate::{AudioSource, Backend, ChannelCount, SampleFormat, SourceError};

/// PulseAudio record stream. Works on PipeWire through pipewire-pulse.
pub struct PulseSource {
   simple: Simple,
   rate: u32,
   channels: ChannelCount,
   bytes: Vec<u8>,
   description: String,
}

impl PulseSource {
   /// The monitor of the default output: what is currently playing.
   pub const DEFAULT_DEVICE: &'static str = "@DEFAULT_MONITOR@";

   /// Connect to the server and start recording `device` (default: [`Self::DEFAULT_DEVICE`]).
   pub fn open(device: Option<&str>, rate: u32, channels: ChannelCount) -> Result<Self, SourceError> {
      let device = device.unwrap_or(Self::DEFAULT_DEVICE);
      let spec = Spec { format: Format::S16le, channels: channels.count() as u8, rate };
      if !spec.is_valid() {
         return Err(SourceError::open(Backend::Pulse, format!("invalid sample spec {rate} Hz")));
      }
      // cava: fragsize = 512 frames, so reads return about every 11 ms at 44.1 kHz.
      let fragsize = (512 * channels.count() * 2) as u32;
      let attr = BufferAttr { maxlength: u32::MAX, tlength: u32::MAX, prebuf: u32::MAX, minreq: u32::MAX, fragsize };
      let simple = Simple::new(None, "kava", Direction::Record, Some(device), "visualizer", &spec, None, Some(&attr))
         .map_err(|e| SourceError::open(Backend::Pulse, format!("{device}: {e}")))?;
      Ok(Self { simple, rate, channels, bytes: vec![0; fragsize as usize], description: format!("pulse: {device}") })
   }
}

impl AudioSource for PulseSource {
   fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
      let ch = self.channels.count();
      let want = (buf.len() / ch * ch * 2).min(self.bytes.len());
      if want == 0 {
         return Ok(0);
      }
      self.simple.read(&mut self.bytes[..want]).map_err(|e| SourceError::stream(Backend::Pulse, e))?;
      Ok(SampleFormat::S16.decode(&self.bytes[..want], buf))
   }

   fn sample_rate(&self) -> u32 {
      self.rate
   }

   fn channels(&self) -> ChannelCount {
      self.channels
   }

   fn description(&self) -> &str {
      &self.description
   }

   fn backend(&self) -> Backend {
      Backend::Pulse
   }
}
