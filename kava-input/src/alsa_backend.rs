use kava_core::ChannelCount;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::{AudioSource, SourceError};

pub struct AlsaSource {
    device: String,
    sample_rate: u32,
    channels: ChannelCount,
    running: Arc<AtomicBool>,
    pcm: Option<alsa::PCM>,
    description: String,
}

impl AudioSource for AlsaSource {
    fn start(&mut self) -> Result<(), SourceError> {
        use alsa::pcm::{Access, Format, PCM};
        use alsa::Direction;

        let pcm = PCM::new(&self.device, Direction::Capture, false)
            .map_err(|e| SourceError::OpenFailed(format!("ALSA open failed: {}", e)))?;

        {
            let hwp = pcm.hw_params_current().map_err(|e| {
                SourceError::OpenFailed(format!("ALSA hw_params failed: {}", e))
            })?;

            hwp.set_access(Access::RWInterleaved)
                .map_err(|e| SourceError::OpenFailed(format!("ALSA set_access: {}", e)))?;

            hwp.set_format(Format::s16())
                .map_err(|e| SourceError::OpenFailed(format!("ALSA set_format: {}", e)))?;

            hwp.set_channels(self.channels.as_int() as u32)
                .map_err(|e| SourceError::OpenFailed(format!("ALSA set_channels: {}", e)))?;

            hwp.set_rate(self.sample_rate, alsa::ValueOr::Nearest)
                .map_err(|e| SourceError::OpenFailed(format!("ALSA set_rate: {}", e)))?;

            // Match cava: period = input_buffer_size / 2 = 512 frames
            hwp.set_period_size_near(512, alsa::ValueOr::Nearest)
                .map_err(|e| SourceError::OpenFailed(format!("ALSA set_period_size: {}", e)))?;

            // Buffer = 2x period
            hwp.set_buffer_size_near(1024)
                .map_err(|e| SourceError::OpenFailed(format!("ALSA set_buffer_size: {}", e)))?;

            pcm.hw_params(&hwp)
                .map_err(|e| SourceError::OpenFailed(format!("ALSA hw_params apply: {}", e)))?;
        }

        pcm.prepare()
            .map_err(|e| SourceError::OpenFailed(format!("ALSA prepare: {}", e)))?;

        self.pcm = Some(pcm);
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
        let pcm = self
            .pcm
            .as_ref()
            .ok_or_else(|| SourceError::StreamError("not started".into()))?;

        if !self.running.load(Ordering::SeqCst) {
            return Ok(0);
        }

        let n_ch = self.channels.as_int();
        let frames = buf.len() / n_ch;
        let mut raw_buf = vec![0i16; frames * n_ch];

        let io = pcm.io_i16().map_err(|e| {
            SourceError::StreamError(format!("ALSA io_i16: {}", e))
        })?;

        match io.readi(&mut raw_buf) {
            Ok(n) => {
                let samples = n * n_ch;
                for i in 0..samples {
                    buf[i] = raw_buf[i] as f32;
                }
                Ok(samples)
            }
            Err(e) if e.errno() == libc::EAGAIN => {
                std::thread::sleep(std::time::Duration::from_millis(5));
                Ok(0)
            }
            Err(e) if e.errno() == libc::EPIPE => {
                pcm.try_recover(e, false)
                    .map_err(|e| SourceError::StreamError(format!("ALSA recover: {}", e)))?;
                Ok(0)
            }
            Err(e) => Err(SourceError::StreamError(format!("ALSA read: {}", e))),
        }
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        self.pcm = None;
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

impl Drop for AlsaSource {
    fn drop(&mut self) {
        self.stop();
    }
}

impl AlsaSource {
    pub fn new(device: &str, sample_rate: u32, channels: ChannelCount) -> Self {
        let description = format!("ALSA: {}", device);
        AlsaSource {
            device: device.to_string(),
            sample_rate,
            channels,
            running: Arc::new(AtomicBool::new(false)),
            pcm: None,
            description,
        }
    }
}
