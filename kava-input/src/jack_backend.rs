use jack::{AudioIn, ClosureProcessHandler, PortFlags};
use kava_core::ChannelCount;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::{AudioSource, SourceError};

pub struct JackSource {
    sample_rate: u32,
    channels: ChannelCount,
    running: Arc<AtomicBool>,
    buffer: Arc<Mutex<Vec<f32>>>,
    description: String,
    alive: Option<thread::JoinHandle<()>>,
}

impl JackSource {
    pub fn new(sample_rate: u32, channels: ChannelCount) -> Self {
        JackSource {
            sample_rate,
            channels,
            running: Arc::new(AtomicBool::new(false)),
            buffer: Arc::new(Mutex::new(Vec::new())),
            description: "JACK: default".into(),
            alive: None,
        }
    }
}

impl AudioSource for JackSource {
    fn start(&mut self) -> Result<(), SourceError> {
        let (client, _status) = jack::Client::new("kava", jack::ClientOptions::NO_START_SERVER)
            .map_err(|e| SourceError::OpenFailed(format!("JACK client open failed: {}", e)))?;

        let n_ch = self.channels.as_int();
        let mut ports = Vec::new();
        let port_names = if n_ch == 2 {
            vec!["L", "R"]
        } else {
            vec!["M"]
        };

        for name in &port_names {
            let port = client
                .register_port(name, AudioIn)
                .map_err(|e| {
                    SourceError::OpenFailed(format!("JACK port register failed: {}", e))
                })?;
            ports.push(port);
        }

        let buffer = self.buffer.clone();
        let running = self.running.clone();
        let running2 = self.running.clone();
        let n_ch_local = n_ch;

        let process_callback =
            move |_: &jack::Client, ps: &jack::ProcessScope| -> jack::Control {
                if !running.load(Ordering::SeqCst) {
                    return jack::Control::Quit;
                }

                if let Ok(mut buf) = buffer.lock() {
                    if n_ch_local == 2 {
                        let l = ports[0].as_slice(ps);
                        let r = ports[1].as_slice(ps);
                        for (&l_val, &r_val) in l.iter().zip(r.iter()) {
                            buf.push(l_val);
                            buf.push(r_val);
                        }
                    } else {
                        let m = ports[0].as_slice(ps);
                        buf.extend_from_slice(m);
                    }
                }

                jack::Control::Continue
            };

        let active_client = client
            .activate_async((), ClosureProcessHandler::new(Box::new(process_callback)))
            .map_err(|e| SourceError::OpenFailed(format!("JACK activate failed: {}", e)))?;

        // Auto-connect to physical output ports
        let ac_client = active_client.as_client();
        let phys_outputs: Vec<String> = ac_client
            .ports(None, None, PortFlags::IS_PHYSICAL | PortFlags::IS_OUTPUT)
            .into_iter()
            .take(n_ch)
            .collect();

        let our_ports: Vec<String> = ac_client
            .ports(Some("kava:*"), None, PortFlags::IS_INPUT)
            .into_iter()
            .take(n_ch)
            .collect();

        for (src, dst) in phys_outputs.iter().zip(our_ports.iter()) {
            let _ = ac_client.connect_ports_by_name(src, dst);
        }

        // Keep the client alive on a background thread
        let handle = thread::spawn(move || {
            let _active = active_client;
            while running2.load(Ordering::SeqCst) {
                thread::sleep(std::time::Duration::from_millis(50));
            }
        });

        self.alive = Some(handle);
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
        if !self.running.load(Ordering::SeqCst) {
            return Ok(0);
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
        if let Some(handle) = self.alive.take() {
            let _ = handle.join();
        }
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

impl Drop for JackSource {
    fn drop(&mut self) {
        self.stop();
    }
}
