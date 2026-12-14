use std::sync::{Arc, Condvar, Mutex};

use jack::contrib::ClosureProcessHandler;
use jack::{AsyncClient, AudioIn, Client, ClientOptions, Control, Port, PortFlags, ProcessScope};

use crate::{AudioSource, Backend, ChannelCount, READ_TIMEOUT, SourceError};

/// Most samples buffered between reads (about a second at 48 kHz stereo).
const CAPACITY: usize = 96_000;

struct Shared {
   samples: Mutex<Vec<f32>>,
   ready: Condvar,
}

type Callback = Box<dyn FnMut(&Client, &ProcessScope) -> Control + Send>;
type Handler = ClosureProcessHandler<(), Callback>;

/// JACK client with one input port per channel.
pub struct JackSource {
   _client: AsyncClient<(), Handler>,
   shared: Arc<Shared>,
   rate: u32,
   channels: ChannelCount,
   description: String,
}

impl JackSource {
   /// Register `kava` with the running server and connect to the ports matching `pattern`
   /// (a JACK port regex; default: monitor ports if any, else physical capture ports).
   pub fn open(pattern: Option<&str>, channels: ChannelCount) -> Result<Self, SourceError> {
      let err = |e: jack::Error| SourceError::open(Backend::Jack, e);
      let (client, _) = Client::new("kava", ClientOptions::NO_START_SERVER).map_err(err)?;
      let rate = client.sample_rate();
      let names: &[&str] = if channels == ChannelCount::Stereo { &["in_left", "in_right"] } else { &["in_mono"] };
      let ports: Vec<Port<AudioIn>> =
         names.iter().map(|n| client.register_port(n, AudioIn::default())).collect::<Result<_, _>>().map_err(err)?;
      let port_names: Vec<String> = ports.iter().filter_map(|p| p.name().ok()).collect();

      let sources = {
         let find = |pat: Option<&str>, flags| client.ports(pat, Some("32 bit float mono audio"), flags);
         match pattern {
            Some(p) => find(Some(p), PortFlags::IS_OUTPUT),
            None => {
               let monitors = find(Some("monitor"), PortFlags::IS_OUTPUT);
               if monitors.is_empty() { find(None, PortFlags::IS_OUTPUT | PortFlags::IS_PHYSICAL) } else { monitors }
            }
         }
      };

      let shared = Arc::new(Shared { samples: Mutex::new(Vec::with_capacity(CAPACITY)), ready: Condvar::new() });
      let cb_shared = shared.clone();
      let process: Callback = Box::new(move |_, ps| {
         // Never block the realtime thread: drop this period if the reader holds the lock.
         if let Ok(mut buf) = cb_shared.samples.try_lock() {
            let frames = ps.n_frames() as usize;
            if buf.len() + frames * ports.len() > CAPACITY {
               buf.clear();
            }
            match ports.as_slice() {
               [mono] => buf.extend_from_slice(mono.as_slice(ps)),
               [l, r] => {
                  for (&a, &b) in l.as_slice(ps).iter().zip(r.as_slice(ps)) {
                     buf.push(a);
                     buf.push(b);
                  }
               }
               _ => {}
            }
            cb_shared.ready.notify_one();
         }
         Control::Continue
      });
      let active = client.activate_async((), ClosureProcessHandler::new(process)).map_err(err)?;

      for (src, dst) in sources.iter().cycle().zip(&port_names) {
         let _ = active.as_client().connect_ports_by_name(src, dst);
      }
      let target = if sources.is_empty() { "unconnected".to_string() } else { sources.join(", ") };
      Ok(Self { _client: active, shared, rate, channels, description: format!("jack: {target}") })
   }
}

impl AudioSource for JackSource {
   fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError> {
      let guard = self.shared.samples.lock().unwrap_or_else(|e| e.into_inner());
      let (mut samples, _) =
         self.shared.ready.wait_timeout_while(guard, READ_TIMEOUT, |s| s.is_empty()).unwrap_or_else(|e| e.into_inner());
      let ch = self.channels.count();
      let n = samples.len().min(buf.len()) / ch * ch;
      buf[..n].copy_from_slice(&samples[..n]);
      samples.drain(..n);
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
      Backend::Jack
   }
}
