use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr};

use crate::{AudioSource, Backend, ChannelCount, READ_TIMEOUT, SourceError};

/// ALSA capture device.
pub struct AlsaSource {
   pcm: PCM,
   rate: u32,
   channels: ChannelCount,
   raw: Vec<i16>,
   description: String,
}

impl AlsaSource {
   /// The capture side of `snd-aloop`, as in cava.
   pub const DEFAULT_DEVICE: &'static str = "hw:Loopback,1";

   /// Open `device` for interleaved 16-bit capture.
   pub fn open(device: &str, rate: u32, channels: ChannelCount) -> Result<Self, SourceError> {
      let err = |what: &str, e: alsa::Error| SourceError::open(Backend::Alsa, format!("{device}: {what}: {e}"));
      let pcm = PCM::new(device, Direction::Capture, false).map_err(|e| err("open", e))?;
      let (rate, channels) = {
         let hwp = HwParams::any(&pcm).map_err(|e| err("hw params", e))?;
         hwp.set_access(Access::RWInterleaved).map_err(|e| err("access", e))?;
         hwp.set_format(Format::s16()).map_err(|e| err("format", e))?;
         hwp.set_channels(channels.count() as u32).map_err(|e| err("channels", e))?;
         hwp.set_rate(rate, ValueOr::Nearest).map_err(|e| err("rate", e))?;
         hwp.set_period_size_near(512, ValueOr::Nearest).map_err(|e| err("period", e))?;
         hwp.set_buffer_size_near(4096).map_err(|e| err("buffer", e))?;
         pcm.hw_params(&hwp).map_err(|e| err("apply", e))?;
         let cur = pcm.hw_params_current().map_err(|e| err("read back", e))?;
         let rate = cur.get_rate().map_err(|e| err("rate", e))?;
         let ch = cur.get_channels().map_err(|e| err("channels", e))?;
         (rate, ChannelCount::from_count(ch as usize).unwrap_or(channels))
      };
      pcm.prepare().map_err(|e| err("prepare", e))?;
      pcm.start().ok();
      Ok(Self { pcm, rate, channels, raw: Vec::new(), description: format!("alsa: {device}") })
   }
}

impl AudioSource for AlsaSource {
   fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
      let ch = self.channels.count();
      let frames = buf.len() / ch;
      if frames == 0 {
         return Ok(0);
      }
      match self.pcm.wait(Some(READ_TIMEOUT.as_millis() as u32)) {
         Ok(false) => return Ok(0),
         Ok(true) => {}
         Err(e) => {
            self.pcm.try_recover(e, true).map_err(|e| SourceError::stream(Backend::Alsa, e))?;
            return Ok(0);
         }
      }
      self.raw.resize(frames * ch, 0);
      let io = self.pcm.io_i16().map_err(|e| SourceError::stream(Backend::Alsa, e))?;
      match io.readi(&mut self.raw) {
         Ok(n) => {
            let n = n * ch;
            for (o, &s) in buf.iter_mut().zip(&self.raw[..n]) {
               *o = s as f32 / 32_768.0;
            }
            Ok(n)
         }
         Err(e) if e.errno() == libc::EAGAIN => Ok(0),
         Err(e) => {
            // overrun (EPIPE) or suspend (ESTRPIPE): recover and carry on
            self.pcm.try_recover(e, true).map_err(|e| SourceError::stream(Backend::Alsa, e))?;
            Ok(0)
         }
      }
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
      Backend::Alsa
   }
}
