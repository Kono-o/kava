use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use arc_swap::ArcSwap;
use crossbeam_channel::{bounded, Sender};

pub use kava_core::{BandValue, Channel, ChannelCount, Frame};

pub mod error {
    pub use kava_core::AnalyzerError;
    pub use kava_input::SourceError;

    #[derive(Clone, Debug, thiserror::Error)]
    pub enum KavaError {
        #[error(transparent)]
        Source(#[from] SourceError),
        #[error(transparent)]
        Analyzer(#[from] AnalyzerError),
        #[error("kava is not running; call start() first")]
        NotRunning,
        #[error("kava is already running")]
        AlreadyRunning,
    }
}
pub use error::KavaError;

/// Backend selection — no auto-detection, no fallback chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    PipeWire,
    Pulse(Option<String>),
    Alsa,
    Jack,
    Fifo(PathBuf),
}

#[derive(Debug)]
enum KavaCommand {
    Bars(usize),
    Cutoffs(f32, f32),
    BassCutoff(f32),
    NoiseReduction(f64),
    Autosens(bool),
    Gravity(f64),
    Integral(f64),
}

struct CaptureConfig {
    sample_rate: u32,
    channels: ChannelCount,
    bars: usize,
    low_hz: f32,
    high_hz: f32,
    bass_hz: f32,
    autosens: bool,
    noise_reduction: f64,
    gravity: f64,
    integral: f64,
}

/// Shared ring buffer matching cava's `struct audio_data`.
/// Input thread writes samples_counter samples at a time.
/// Main loop pulls samples_per_frame driven by render rate.
struct SharedAudio {
    /// Interleaved sample buffer (matches `cava_in`).
    buffer: Vec<f64>,
    /// Number of valid samples in buffer (matches `samples_counter`).
    samples_counter: usize,
    /// Total buffer capacity (matches `cava_buffer_size`).
    capacity: usize,
}

struct SharedState {
    frame: ArcSwap<Frame>,
    last_error: Mutex<Option<KavaError>>,
    running: AtomicBool,
    subscribers: Mutex<Vec<Sender<Frame>>>,
    audio: Mutex<SharedAudio>,
    analyzer: Mutex<Option<kava_core::Analyzer>>,
    cmd_rx: Mutex<Option<crossbeam_channel::Receiver<KavaCommand>>>,
}

pub struct Kava {
    backend: Backend,
    sample_rate: u32,
    channels: ChannelCount,
    bars: usize,
    low_cutoff_hz: f32,
    high_cutoff_hz: f32,
    bass_cutoff_hz: f32,
    noise_reduction: f64,
    autosens: bool,
    gravity: f64,
    integral: f64,
    cmd_sender: Option<Sender<KavaCommand>>,
    shared: Arc<SharedState>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Kava {
    pub fn new(backend: Backend) -> Result<Self, KavaError> {
        let shared = Arc::new(SharedState {
            frame: ArcSwap::new(Arc::new(Frame {
                bands: Vec::new(),
                rms: 0.0,
                silent: true,
                channels: ChannelCount::Mono,
                autosens_gain: 1.0,
            })),
            last_error: Mutex::new(None),
            running: AtomicBool::new(false),
            subscribers: Mutex::new(Vec::new()),
            audio: Mutex::new(SharedAudio {
                buffer: vec![0.0; 16384],
                samples_counter: 0,
                capacity: 16384,
            }),
            analyzer: Mutex::new(None),
            cmd_rx: Mutex::new(None),
        });

        let mut kava = Kava {
            backend: backend.clone(),
            sample_rate: 44100,
            channels: ChannelCount::Stereo,
            bars: 32,
            low_cutoff_hz: 50.0,
            high_cutoff_hz: 8000.0,
            bass_cutoff_hz: 100.0,
            noise_reduction: 0.77,
            autosens: true,
            gravity: 1.5,
            integral: 1.0,
            cmd_sender: None,
            shared: shared.clone(),
            handle: None,
        };

        kava.start()?;
        Ok(kava)
    }

    pub fn start(&mut self) -> Result<(), KavaError> {
        if self.shared.running.load(Ordering::SeqCst) {
            return Err(KavaError::AlreadyRunning);
        }

        let (cmd_tx, cmd_rx) = bounded::<KavaCommand>(16);
        self.cmd_sender = Some(cmd_tx);
        *self.shared.cmd_rx.lock().unwrap() = Some(cmd_rx);

        let source = self.create_source()?;
        let shared = self.shared.clone();
        let config = CaptureConfig {
            sample_rate: self.sample_rate,
            channels: self.channels,
            bars: self.bars,
            low_hz: self.low_cutoff_hz,
            high_hz: self.high_cutoff_hz,
            bass_hz: self.bass_cutoff_hz,
            autosens: self.autosens,
            noise_reduction: self.noise_reduction,
            gravity: self.gravity,
            integral: self.integral,
        };

        let handle = thread::spawn(move || {
            capture_loop(source, shared, config);
        });

        self.handle = Some(handle);
        self.shared.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn stop(&mut self) {
        self.shared.running.store(false, Ordering::SeqCst);
        self.cmd_sender = None;
        *self.shared.cmd_rx.lock().unwrap() = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    pub fn latest_frame(&self) -> Frame {
        (**self.shared.frame.load()).clone()
    }

    /// Process one visual frame — matches cava's main loop.
    /// Pulls `samples_per_frame` samples from the shared buffer (driven by render
    /// rate), feeds them to the analyzer, and stores the result.
    pub fn process_frame(&self) -> Option<Frame> {
        let n_ch = self.channels.as_int();
        let rate = self.sample_rate;
        let target_fps = 60u32;

        // How many samples (total, across channels) the main loop needs per frame.
        // matches cava: samples_per_frame = audio.rate / p.framerate
        let samples_per_frame = (rate / target_fps) as usize * n_ch;

        // Pull samples from shared buffer — matches cava's main loop mutex section
        let samples = {
            let mut audio = self.shared.audio.lock().unwrap();
            if audio.samples_counter == 0 {
                return None;
            }

            // Use all available if less than requested, like cava
            let to_use = samples_per_frame.min(audio.samples_counter);

            // Copy out the samples we'll process (f64→f32 for analyzer)
            let mut buf: Vec<f32> = Vec::with_capacity(to_use);
            for i in 0..to_use {
                buf.push(audio.buffer[i] as f32);
            }

            // Shift remaining samples forward — matches cava's memmove
            let remaining = audio.samples_counter - to_use;
            for n in 0..remaining {
                audio.buffer[n] = audio.buffer[n + to_use];
            }
            audio.samples_counter = remaining;

            buf
        };

        // Process commands — matches cava's main loop command handling
        if let Some(cmd_rx) = self.shared.cmd_rx.lock().unwrap().as_ref() {
            while let Ok(cmd) = cmd_rx.try_recv() {
                if let Some(ref mut analyzer) = *self.shared.analyzer.lock().unwrap() {
                    match cmd {
                        KavaCommand::Bars(b) => {
                            let _ = analyzer.set_bars(b);
                        }
                        KavaCommand::Cutoffs(low, high) => {
                            let _ = analyzer.set_cutoffs(low, high);
                        }
                        KavaCommand::BassCutoff(hz) => {
                            let _ = analyzer.set_bass_cutoff(hz);
                        }
                        KavaCommand::NoiseReduction(v) => analyzer.set_noise_reduction(v),
                        KavaCommand::Autosens(v) => analyzer.set_autosens(v),
                        KavaCommand::Gravity(v) => analyzer.set_gravity(v),
                        KavaCommand::Integral(v) => analyzer.set_integral(v),
                    }
                }
            }
        }

        // Process samples — matches cava_execute(audio.cava_in, samples_to_use, cava_out, plan)
        let mut guard = self.shared.analyzer.lock().unwrap();
        let analyzer = guard.as_mut()?;
        if let Some(frame) = analyzer.process(&samples) {
            drop(guard);
            self.shared.frame.store(Arc::new(frame.clone()));
            if let Ok(subs) = self.shared.subscribers.lock() {
                for tx in subs.iter() {
                    let _ = tx.try_send(frame.clone());
                }
            }
            *self.shared.last_error.lock().unwrap() = None;
            Some(frame)
        } else {
            None
        }
    }

    pub fn subscribe(&self) -> FrameReceiver {
        let (tx, rx) = bounded(4);
        self.shared.subscribers.lock().unwrap().push(tx);
        FrameReceiver(rx)
    }

    // Setters
    pub fn set_bars(&mut self, bars: usize) {
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::Bars(bars));
        }
        self.bars = bars;
    }

    pub fn set_cutoffs(&mut self, low_hz: f32, high_hz: f32) -> Result<(), KavaError> {
        if low_hz >= high_hz {
            return Err(KavaError::Analyzer(
                kava_core::AnalyzerError::InvalidCutoffOrder {
                    low: low_hz,
                    high: high_hz,
                },
            ));
        }
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::Cutoffs(low_hz, high_hz));
        }
        self.low_cutoff_hz = low_hz;
        self.high_cutoff_hz = high_hz;
        Ok(())
    }

    pub fn set_bass_cutoff(&mut self, hz: f32) -> Result<(), KavaError> {
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::BassCutoff(hz));
        }
        self.bass_cutoff_hz = hz;
        Ok(())
    }

    pub fn set_noise_reduction(&mut self, value: f64) {
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::NoiseReduction(value));
        }
        self.noise_reduction = value;
    }

    pub fn set_autosens(&mut self, enabled: bool) {
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::Autosens(enabled));
        }
        self.autosens = enabled;
    }

    pub fn set_gravity(&mut self, value: f64) {
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::Gravity(value));
        }
        self.gravity = value;
    }

    pub fn set_integral(&mut self, value: f64) {
        if let Some(ref tx) = self.cmd_sender {
            let _ = tx.try_send(KavaCommand::Integral(value));
        }
        self.integral = value;
    }

    pub fn set_backend(&mut self, backend: Backend) -> Result<(), KavaError> {
        self.stop();
        self.backend = backend;
        self.start()
    }

    // Getters
    pub fn bars(&self) -> usize {
        self.bars
    }
    pub fn low_cutoff_hz(&self) -> f32 {
        self.low_cutoff_hz
    }
    pub fn high_cutoff_hz(&self) -> f32 {
        self.high_cutoff_hz
    }
    pub fn bass_cutoff_hz(&self) -> f32 {
        self.bass_cutoff_hz
    }
    pub fn noise_reduction(&self) -> f64 {
        self.noise_reduction
    }
    pub fn autosens(&self) -> bool {
        self.autosens
    }
    pub fn gravity(&self) -> f64 {
        self.gravity
    }
    pub fn integral(&self) -> f64 {
        self.integral
    }
    pub fn backend(&self) -> &Backend {
        &self.backend
    }
    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn channels(&self) -> ChannelCount {
        self.channels
    }

    pub fn last_error(&self) -> Option<KavaError> {
        self.shared.last_error.lock().ok().and_then(|e| e.clone())
    }

    fn create_source(&self) -> Result<Box<dyn kava_input::AudioSource>, KavaError> {
        match &self.backend {
            Backend::Fifo(path) => Ok(Box::new(kava_input::fifo::FifoSource::new(
                path.clone(),
                self.sample_rate,
                self.channels,
            ))),
            Backend::PipeWire => {
                #[cfg(feature = "pipewire")]
                {
                    Ok(Box::new(kava_input::pipewire_backend::PipeWireSource::new(
                        self.sample_rate,
                        self.channels,
                    )))
                }
                #[cfg(not(feature = "pipewire"))]
                Err(KavaError::Source(kava_input::SourceError::BackendUnavailable(
                    "PipeWire feature not enabled".into(),
                )))
            }
            Backend::Pulse(ref device) => {
                #[cfg(feature = "pulse")]
                {
                    Ok(Box::new(kava_input::pulse_backend::PulseSource::new(
                        self.sample_rate,
                        self.channels,
                        device.as_deref(),
                    )))
                }
                #[cfg(not(feature = "pulse"))]
                Err(KavaError::Source(kava_input::SourceError::BackendUnavailable(
                    "PulseAudio feature not enabled".into(),
                )))
            }
            Backend::Alsa => {
                #[cfg(feature = "alsa")]
                {
                    Ok(Box::new(kava_input::alsa_backend::AlsaSource::new(
                        "default",
                        self.sample_rate,
                        self.channels,
                    )))
                }
                #[cfg(not(feature = "alsa"))]
                Err(KavaError::Source(kava_input::SourceError::BackendUnavailable(
                    "ALSA feature not enabled".into(),
                )))
            }
            Backend::Jack => {
                #[cfg(feature = "jack")]
                {
                    Ok(Box::new(kava_input::jack_backend::JackSource::new(
                        self.sample_rate,
                        self.channels,
                    )))
                }
                #[cfg(not(feature = "jack"))]
                Err(KavaError::Source(kava_input::SourceError::BackendUnavailable(
                    "JACK feature not enabled".into(),
                )))
            }
        }
    }
}

impl Drop for Kava {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Input thread — matches cava's `input_pulse()` + `write_to_cava_input_buffers()`.
/// Reads audio from source, writes interleaved f64 samples into the shared ring
/// buffer under a mutex lock. Runs independently of the render rate.
fn capture_loop(
    mut source: Box<dyn kava_input::AudioSource>,
    shared: Arc<SharedState>,
    config: CaptureConfig,
) {
    let mut analyzer = match kava_core::Analyzer::new(config.sample_rate, config.channels) {
        Ok(a) => a,
        Err(e) => {
            *shared.last_error.lock().unwrap() = Some(KavaError::Analyzer(e));
            return;
        }
    };

    let _ = analyzer.set_bars(config.bars);
    let _ = analyzer.set_cutoffs(config.low_hz, config.high_hz);
    let _ = analyzer.set_bass_cutoff(config.bass_hz);
    analyzer.set_noise_reduction(config.noise_reduction);
    analyzer.set_autosens(config.autosens);
    analyzer.set_gravity(config.gravity);
    analyzer.set_integral(config.integral);

    *shared.analyzer.lock().unwrap() = Some(analyzer);

    if let Err(e) = source.start() {
        *shared.last_error.lock().unwrap() = Some(KavaError::Source(e));
        return;
    }

    // Drain stale audio from before we opened the stream.
    let mut drain_buf = vec![0f32; 4096];
    for _ in 0..4 {
        if source.read(&mut drain_buf).unwrap_or(0) == 0 {
            break;
        }
    }

    // Reset samples_counter
    {
        let mut audio = shared.audio.lock().unwrap();
        audio.samples_counter = 0;
    }

    // Input thread loop — reads audio, writes to shared buffer.
    // Matches cava's input_pulse() thread: blocking read, then write_to_cava_input_buffers().
    let mut read_buf = vec![0f32; 4096];

    while shared.running.load(Ordering::SeqCst) {
        match source.read(&mut read_buf) {
            Ok(n) if n > 0 => {
                *shared.last_error.lock().unwrap() = None;
                // Write samples into shared buffer — matches write_to_cava_input_buffers()
                let mut audio = shared.audio.lock().unwrap();

                // Buffer overflow check — matches cava
                if audio.samples_counter + n > audio.capacity {
                    audio.buffer.iter_mut().for_each(|s| *s = 0.0);
                    audio.samples_counter = 0;
                }

                let start = audio.samples_counter;
                for (i, sample) in read_buf.iter().enumerate().take(n) {
                    audio.buffer[start + i] = *sample as f64;
                }
                audio.samples_counter = start + n;
            }
            Ok(_) => {}
            Err(e) => {
                *shared.last_error.lock().unwrap() = Some(KavaError::Source(e));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }

    source.stop();
}

/// Returned by `Kava::subscribe()`.
pub struct FrameReceiver(crossbeam_channel::Receiver<Frame>);

#[derive(Debug, thiserror::Error)]
#[error("Kava's capture thread has stopped; no further frames will arrive")]
pub struct RecvError;

impl FrameReceiver {
    pub fn recv(&self) -> Result<Frame, RecvError> {
        self.0.recv().map_err(|_| RecvError)
    }

    pub fn try_recv(&self) -> Result<Option<Frame>, RecvError> {
        match self.0.try_recv() {
            Ok(frame) => Ok(Some(frame)),
            Err(crossbeam_channel::TryRecvError::Empty) => Ok(None),
            Err(crossbeam_channel::TryRecvError::Disconnected) => Err(RecvError),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Frame> + '_ {
        self.0.iter()
    }
}
