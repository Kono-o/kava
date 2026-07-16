use std::fs::File;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use kava_core::ChannelCount;

use crate::{AudioSource, SourceError};

pub struct FifoSource {
    path: PathBuf,
    sample_rate: u32,
    channels: ChannelCount,
    fd: Option<File>,
    should_stop: Arc<AtomicBool>,
    description: String,
}

impl FifoSource {
    pub fn new(path: PathBuf, sample_rate: u32, channels: ChannelCount) -> Self {
        let description = format!("FIFO: {}", path.display());
        FifoSource {
            path,
            sample_rate,
            channels,
            fd: None,
            should_stop: Arc::new(AtomicBool::new(false)),
            description,
        }
    }
}

impl AudioSource for FifoSource {
    fn start(&mut self) -> Result<(), SourceError> {
        let file = File::open(&self.path)
            .map_err(|e| SourceError::OpenFailed(format!("{}: {}", self.path.display(), e)))?;

        // Set non-blocking via libc fcntl
        let raw_fd = file.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(raw_fd, libc::F_GETFL);
            libc::fcntl(raw_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }

        self.fd = Some(file);
        self.should_stop.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
        let fd = self
            .fd
            .as_ref()
            .ok_or_else(|| SourceError::StreamError("not started".into()))?;

        let raw_fd = fd.as_raw_fd();
        let bytes_per_sample = 2; // S16LE
        let bytes_needed = buf.len() * bytes_per_sample;
        let mut raw_buf = vec![0u8; bytes_needed];
        let mut offset = 0;

        while offset < bytes_needed {
            if self.should_stop.load(Ordering::SeqCst) {
                return Ok(0);
            }

            let remaining = &mut raw_buf[offset..];
            let n = unsafe {
                libc::read(
                    raw_fd,
                    remaining.as_mut_ptr() as *mut libc::c_void,
                    remaining.len(),
                )
            };

            if n > 0 {
                offset += n as usize;
            } else {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        let n_samples = buf.len();
        for i in 0..n_samples {
            let lo = raw_buf[i * 2] as u16;
            let hi = raw_buf[i * 2 + 1] as u16;
            let sample = ((hi << 8 | lo) as i16) as f32;
            buf[i] = sample;
        }

        Ok(n_samples)
    }

    fn stop(&mut self) {
        self.should_stop.store(true, Ordering::SeqCst);
        self.fd = None;
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn description(&self) -> String {
        self.description.clone()
    }
}

impl Drop for FifoSource {
    fn drop(&mut self) {
        self.stop();
    }
}
