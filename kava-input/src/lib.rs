use kava_core::ChannelCount;

/// A source of raw interleaved audio samples.
pub trait AudioSource: Send {
    /// Begin capturing. Must be called before `read`.
    fn start(&mut self) -> Result<(), SourceError>;

    /// Blocking read of interleaved f32 samples. Returns number of samples written.
    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError>;

    /// Stop capturing and release resources. Called on drop as well.
    fn stop(&mut self);

    fn sample_rate(&self) -> u32;
    fn channels(&self) -> ChannelCount;

    /// Human-readable device/stream name.
    fn description(&self) -> String;
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum SourceError {
    #[error("backend unavailable: {0}")]
    BackendUnavailable(String),
    #[error("failed to open device/stream: {0}")]
    OpenFailed(String),
    #[error("capture stream error: {0}")]
    StreamError(String),
    #[error("backend does not support the requested format")]
    UnsupportedFormat,
}

// Feature-gated backend modules
#[cfg(feature = "fifo")]
pub mod fifo;

#[cfg(feature = "pipewire")]
pub mod pipewire_backend;

#[cfg(feature = "pulse")]
pub mod pulse_backend;

#[cfg(feature = "alsa")]
pub mod alsa_backend;

#[cfg(feature = "jack")]
pub mod jack_backend;
