#![allow(unsafe_code)] // poll(2)

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;

use crate::{AudioSource, Backend, ChannelCount, READ_TIMEOUT, SampleFormat, SourceError};

/// Named pipe of raw interleaved samples, e.g. mpd's `fifo` output.
///
/// The pipe is opened read-write so that it never reports end-of-file when the writer goes
/// away; reads wait (up to [`READ_TIMEOUT`]) for data instead.
pub struct FifoSource {
   file: File,
   rate: u32,
   channels: ChannelCount,
   format: SampleFormat,
   bytes: Vec<u8>,
   /// Bytes of an incomplete frame carried to the next read.
   carry: usize,
   description: String,
}

impl FifoSource {
   /// mpd's conventional FIFO path.
   pub const DEFAULT_PATH: &'static str = "/tmp/mpd.fifo";

   /// Open the FIFO at `path`. The format is not in the stream, so `rate`, `channels` and
   /// `format` must match the writer.
   pub fn open(path: &str, rate: u32, channels: ChannelCount, format: SampleFormat) -> Result<Self, SourceError> {
      let file = OpenOptions::new()
         .read(true)
         .write(true)
         .custom_flags(libc::O_NONBLOCK)
         .open(path)
         .map_err(|e| SourceError::open(Backend::Fifo, format!("{path}: {e}")))?;
      Ok(Self { file, rate, channels, format, bytes: Vec::new(), carry: 0, description: format!("fifo: {path}") })
   }

   fn wait_readable(&self) -> Result<bool, SourceError> {
      let mut pfd = libc::pollfd { fd: self.file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
      // SAFETY: one valid pollfd, count 1.
      let r = unsafe { libc::poll(&mut pfd, 1, READ_TIMEOUT.as_millis() as libc::c_int) };
      if r < 0 {
         let e = std::io::Error::last_os_error();
         if e.kind() == ErrorKind::Interrupted {
            return Ok(false);
         }
         return Err(SourceError::stream(Backend::Fifo, e));
      }
      Ok(r > 0)
   }
}

impl AudioSource for FifoSource {
   fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
      let frame_bytes = self.format.bytes() * self.channels.count();
      let frames = buf.len() / self.channels.count();
      if frames == 0 || !self.wait_readable()? {
         return Ok(0);
      }
      self.bytes.resize(frames * frame_bytes, 0);
      let got = match self.file.read(&mut self.bytes[self.carry..]) {
         Ok(n) => n,
         Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => 0,
         Err(e) => return Err(SourceError::stream(Backend::Fifo, e)),
      };
      let have = self.carry + got;
      let whole = have / frame_bytes * frame_bytes;
      let n = self.format.decode(&self.bytes[..whole], buf);
      self.bytes.copy_within(whole..have, 0);
      self.carry = have - whole;
      Ok(n)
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
      Backend::Fifo
   }
}
