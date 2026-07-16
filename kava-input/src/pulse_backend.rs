use kava_core::ChannelCount;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::{AudioSource, SourceError};

pub struct PulseSource {
    device: Option<String>,
    sample_rate: u32,
    channels: ChannelCount,
    running: Arc<AtomicBool>,
    simple: Option<libpulse_simple_binding::Simple>,
    description: String,
}

impl AudioSource for PulseSource {
    fn start(&mut self) -> Result<(), SourceError> {
        use libpulse_binding::def::BufferAttr;
        use libpulse_binding::sample::{Format, Spec};
        use libpulse_binding::stream::Direction;
        use libpulse_simple_binding::Simple;

        let spec = Spec {
            format: Format::S16le,
            channels: self.channels.as_int() as u8,
            rate: self.sample_rate,
        };

        // Match cava exactly: input_buffer_size = BUFFER_SIZE * channels = 512 * ch,
        // fragsize = input_buffer_size * format / 8 = 512 * ch * 16 / 8 = 512 * ch * 2
        let fragsize = (512 * self.channels.as_int() * 2) as u32;
        let maxlength = u32::MAX;
        let attr = BufferAttr {
            maxlength,
            tlength: u32::MAX,
            prebuf: u32::MAX,
            minreq: u32::MAX,
            fragsize,
        };

        let simple = Simple::new(
            None,                       // default server
            "kava",                     // app name
            Direction::Record,          // capture
            self.device.as_deref(),     // device (None = default source)
            "kava capture",             // stream description
            &spec,
            None,                       // default channel map
            Some(&attr),
        )
        .map_err(|e| SourceError::OpenFailed(format!("PulseAudio open failed: {:?}", e)))?;

        self.simple = Some(simple);
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
        let simple = self
            .simple
            .as_ref()
            .ok_or_else(|| SourceError::StreamError("not started".into()))?;

        if !self.running.load(Ordering::SeqCst) {
            return Ok(0);
        }

        let n_ch = self.channels.as_int();
        let frames = buf.len() / n_ch;
        let byte_len = frames * n_ch * 2; // S16LE = 2 bytes per sample
        let mut raw = vec![0u8; byte_len];

        simple
            .read(&mut raw)
            .map_err(|e| SourceError::StreamError(format!("PulseAudio read: {:?}", e)))?;

        // S16LE bytes to f32
        let samples = raw.len() / 2;
        for i in 0..samples {
            let lo = raw[i * 2] as u16;
            let hi = raw[i * 2 + 1] as u16;
            buf[i] = ((hi << 8 | lo) as i16) as f32;
        }

        Ok(samples)
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        self.simple = None; // Drop calls pa_simple_free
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

impl Drop for PulseSource {
    fn drop(&mut self) {
        self.stop();
    }
}

impl PulseSource {
    pub fn new(sample_rate: u32, channels: ChannelCount, device: Option<&str>) -> Self {
        let desc = match device {
            Some(d) => format!("PulseAudio: {d}"),
            None => "PulseAudio: default source".into(),
        };
        PulseSource {
            device: device.map(String::from),
            sample_rate,
            channels,
            running: Arc::new(AtomicBool::new(false)),
            simple: None,
            description: desc,
        }
    }
}
