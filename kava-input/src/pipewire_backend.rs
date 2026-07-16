use kava_core::ChannelCount;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::{AudioSource, SourceError};

pub struct PipeWireSource {
    sample_rate: u32,
    channels: ChannelCount,
    running: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<f32>>>,
    description: String,
}

impl PipeWireSource {
    pub fn new(sample_rate: u32, channels: ChannelCount) -> Self {
        PipeWireSource {
            sample_rate,
            channels,
            running: Arc::new(AtomicBool::new(false)),
            buffer: Arc::new(Mutex::new(Vec::new())),
            description: "PipeWire: default output".into(),
        }
    }
}

impl AudioSource for PipeWireSource {
    fn start(&mut self) -> Result<(), SourceError> {
        self.running.store(true, Ordering::SeqCst);

        let running = self.running.clone();
        let buffer = self.buffer.clone();
        let sample_rate = self.sample_rate;
        let n_ch = self.channels.as_int() as u32;

        // Initialize PipeWire
        pipewire::init();

        let mainloop =
            pipewire::main_loop::MainLoop::new(None).map_err(|e| {
                SourceError::OpenFailed(format!("Failed to create PipeWire main loop: {}", e))
            })?;

        let stream = pipewire::stream::Stream::new(
            &mainloop,
            "kava",
            pipewire::properties::properties! {
                *pipewire::keys::MEDIA_TYPE => "Audio",
                *pipewire::keys::MEDIA_CATEGORY => "Capture",
                *pipewire::keys::MEDIA_ROLE => "Music",
            },
        )
        .map_err(|e| SourceError::OpenFailed(format!("Failed to create PipeWire stream: {}", e)))?;

        // Set up format
        let values: Vec<u8> = vec![0; 1024];
        let mut builder = pipewire::spa::pod::PodSerializer::new(std::io::Cursor::new(values));
        let format = pipewire::spa::param::audio::AudioInfoRaw {
            media_type: Some(pipewire::spa::param::MediaType::Audio),
            media_subtype: Some(pipewire::spa::param::MediaSubtype::Raw),
            format: Some(pipewire::spa::param::audio::AudioFormat::S16LE),
            rate: Some(sample_rate),
            channels: Some(n_ch),
            position: if n_ch == 2 {
                Some([
                    pipewire::spa::param::audio::AudioPosition::FL,
                    pipewire::spa::param::audio::AudioPosition::FR,
                ])
            } else {
                None
            },
        };
        format.serialize(&mut builder).map_err(|e| {
            SourceError::OpenFailed(format!("Failed to serialize format: {}", e))
        })?;

        let obj = builder.into_inner();
        let values = obj.0;
        let pod = pipewire::spa::pod::Pod::from_bytes(&values).map_err(|e| {
            SourceError::OpenFailed(format!("Failed to create pod: {}", e))
        })?;

        stream
            .connect(
                pipewire::spa::Direction::Input,
                None,
                pipewire::stream::StreamFlags::AUTOCONNECT
                    | pipewire::stream::StreamFlags::MAP_BUFFERS
                    | pipewire::stream::StreamFlags::RT_PROCESS,
                std::slice::from_ref(&pod),
            )
            .map_err(|e| {
                SourceError::OpenFailed(format!("Failed to connect PipeWire stream: {}", e))
            })?;

        // Set up process callback
        let buffer_clone = buffer.clone();
        let running_clone = running.clone();
        stream.set_process_callback(move |stream| {
            if !running_clone.load(Ordering::SeqCst) {
                mainloop.quit();
                return;
            }

            if let Ok(mut buffer) = buffer_clone.lock() {
                if let Ok(mut peek) = stream.dequeue_buffer() {
                    if let Some(data) = peek.datas_mut().first_mut() {
                        if let Some(chunks) = data.chunk() {
                            let size = chunks.size() as usize;
                            let chunk_size = size / std::mem::size_of::<i16>();
                            if let Some(slice) = data.data() {
                                let samples: Vec<f32> = slice[..size]
                                    .chunks_exact(2)
                                    .map(|chunk| {
                                        let lo = chunk[0] as u16;
                                        let hi = chunk[1] as u16;
                                        ((hi << 8 | lo) as i16) as f32
                                    })
                                    .collect();
                                buffer.extend_from_slice(&samples);
                            }
                        }
                    }
                }
            }
        });

        // Spawn the main loop thread
        std::thread::spawn(move || {
            mainloop.run();
        });

        Ok(())
    }

    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
        if !self.running.load(Ordering::SeqCst) {
            return Err(SourceError::StreamError("PipeWire not running".into()));
        }

        loop {
            {
                let mut buffer = self.buffer.lock().map_err(|e| {
                    SourceError::StreamError(format!("Lock poisoned: {}", e))
                })?;

                if !buffer.is_empty() {
                    let n = buf.len().min(buffer.len());
                    buf[..n].copy_from_slice(&buffer[..n]);
                    buffer.drain(..n);
                    return Ok(n);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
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

impl Drop for PipeWireSource {
    fn drop(&mut self) {
        self.stop();
    }
}
