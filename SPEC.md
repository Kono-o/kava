# Kava: Project Specification

## 1. What this project is

Kava is a Rust reimplementation of [cava](https://github.com/karlstav/cava) (Console-based Audio
Visualizer for ALSA) as a **library**, not an application. Cava is a terminal program that captures
audio, runs it through an FFT-based analyzer, and renders bars to a terminal or SDL window. Kava
keeps the capture-and-analyze half and throws away all of cava's rendering. In its place, Kava
exposes a clean, dynamically-configurable Rust API that hands back structured numerical data every
frame. What to draw with that data, and how, is entirely the caller's problem — a terminal renderer,
a GPU shader, a GTK widget, a game HUD, whatever.

Cava earns its correctness from years of hand-tuned constants (EQ curves, gravity/fall physics,
autosens behavior) that make the bars *feel* musical rather than just numerically accurate. None of
that tuning is up for revision in this project — the goal is a faithful, verified port, not a
redesign of the DSP. The redesign is entirely in the API/architecture layer around it.

Linux only. No macOS/Windows support, no plans for it.

## 2. Reference material

Clone the original before doing anything else, into the current working directory (this clone is
reference material only — see section 3.1 and the `.gitignore` in section 3.2 for why it must never
be committed to the project's own repo):

```
git clone --depth 1 https://github.com/karlstav/cava.git ./cava-reference
```

The two files that matter most:

- `cavacore.c` / `cavacore.h` (~700 lines) — the DSP core: FFT setup, log-spaced frequency bucket
  assignment, hardcoded EQ compensation curve, gravity/peak/integral smoothing, autosens (automatic
  gain). This is the thing being ported into `kava-core`.
- `input/*.c` / `input/*.h` — one file per capture backend (alsa, pulse, pipewire, jack, fifo, sndio,
  oss, portaudio, coreaudio, winscap, shmem). Only five matter here: **pipewire, pulse, alsa, jack,
  fifo**. Study these for the actual capture logic (open device, negotiate format, read loop,
  shutdown), not for their CLI/config integration in `cava.c`/`config.c` — that plumbing is being
  replaced by the Rust API and should not be ported.

Do not port `cava.c`, `config.c`, or anything under `output/`. Those are the CLI, INI config
parser, and renderers respectively — none of it belongs in this library.

**Read before writing any code.** The agent should open and actually read `cavacore.c` in full
(it's short) before starting the port. Do not port from memory or from general knowledge of how
audio visualizers work — cava's specific constants and edge-case handling (bar cutoff collision
resolution, the two-different-FFT-size bass/treble split, the exact gravity formula) are the
entire value of doing a "port" instead of a "reimplementation," and they are not guessable.

## 3. Workspace layout

GitHub repo: `Kono-o/kava`. Note the facade crate itself is named `kava-lib`, not `kava` — the name
`kava` is already taken on crates.io. The repo, project, and CLI-facing name are all still "kava";
only the crates.io package name of the facade crate differs.

```
kava/                    # repo root == cargo workspace root (Kono-o/kava)
├── Cargo.toml            # workspace manifest
├── .gitignore            # see 3.2 — keeps reference clone, build artifacts, test fixtures out
├── kava-core/            # ported cavacore.c — pure DSP, zero I/O, no audio backend deps
├── kava-input/           # AudioSource trait + 5 backend implementations
├── kava-lib/             # facade crate — the actual public API, what users depend on
├── parity-tests/         # gitignored build output only — see 3.2; the harness's own Rust/C
│                         #   source under parity-tests/src (or similar) IS committed, only its
│                         #   build artifacts and generated fixtures are ignored
└── cava-reference/       # gitignored entirely — the cloned original C project, local-only
```

Only `kava-lib` (the facade crate) is meant to be a direct dependency for typical users. `kava-core`
and `kava-input` are usable standalone (e.g. someone wanting only the DSP with their own capture
loop, or only PipeWire capture with their own analysis), but the common path is depending on
`kava-lib` alone.

Crate names on crates.io (if ever published): `kava-core`, `kava-input`, `kava-lib`.

### 3.1 Why the C reference clone must stay local-only

`cava-reference/` (the clone of the original project) exists purely as reading material and as the
build input for the parity-test harness (section 7). It is not part of the Rust project, contains
no Rust code, and its own repo/license/history has nothing to do with this one. It must never be
committed — see the `.gitignore` below.

### 3.2 `.gitignore`

The committed repo should contain only the three Rust crates, the workspace manifest, and normal
project files (README, LICENSE, this spec, CI config if added). No C sources, no build artifacts,
no local test fixtures, no editor cruft. Use this `.gitignore` at the repo root:

```gitignore
# The cloned C reference project — local reading/parity-testing material only,
# never part of this Rust project, never committed.
/cava-reference/

# Parity test harness build artifacts (compiled cavacore.o/.a, C test binaries,
# any bindgen output cached to disk, dumped comparison fixture files).
/parity-tests/target/
/parity-tests/*.o
/parity-tests/*.a
/parity-tests/fixtures/*.csv
/parity-tests/fixtures/*.bin

# Standard Rust build output
/target/
**/target/

# Editor/OS cruft
.vscode/
.idea/
*.swp
.DS_Store
```

Note on `Cargo.lock`: standard guidance is to commit it for binaries and skip it for pure libraries.
Since `kava-lib` may ship an example binary (section 8, step 6) that people might run directly from
a checkout, committing `Cargo.lock` is reasonable here — pick one approach and be consistent about
it rather than leaving it ambiguous.

## 4. kava-core: the ported DSP

### 4.1 Scope

Direct, faithful port of `cavacore.c`/`cavacore.h`. No I/O, no threads, no knowledge of ALSA/PulseAudio/
anything else. Pure function: caller pushes interleaved `f64` (or `f32`, see 4.4) samples in, gets bar
magnitudes out. This crate should be usable in a `no_std`-adjacent sense in spirit (no file I/O, no
networking, no OS audio APIs) even though it will pull in `std` for `Vec` etc.

### 4.2 Port procedure

1. Translate `struct cava_plan` into a Rust struct (`Analyzer` internal state). Replace `malloc`'d
   C arrays with `Vec<f64>` / `Vec<usize>` / `Vec<f32>` as appropriate. No raw pointers, no unsafe
   required for this part.
2. Port `cava_init` **line-by-line**, preserving variable names and operation order. This function's
   correctness depends on order-dependent logic (each bar's cutoff can depend on the previous bar's
   already-adjusted cutoff in the collision-resolution loop around line 237-266 of `cavacore.c`).
   Do not "clean up" or reorder this logic while translating — port first, refactor never (if it
   ain't broke...), since refactoring-while-translating is exactly how subtle bugs get introduced
   that still produce plausible-looking output.
3. Port `cava_execute` line-by-line: input buffer shift, Hann windowing (two window sizes — bass
   buffer and mid/treble buffer), FFT execution, per-bar magnitude summation via `hypot`, EQ
   application, autosens scaling, then the gravity/peak/integral smoothing block.
4. Replace FFTW (`fftw_plan_dft_r2c_1d`, `fftw_execute`) with the `realfft` crate, which wraps
   `rustfft` specifically for the real-input/complex-output case cava uses. No exotic FFTW behavior
   is used (no wisdom files, no in-place transforms, no batched plans) — this is a straightforward
   swap.
5. Preserve the exact constants: the `1/2^28` EQ normalization factor, the `0.028` fall increment,
   the `gravity_mod`/`integral_mod`/`framerate_mod` formulas, the `100` Hz hardcoded bass cutoff, the
   `min_bandwidth` collision-avoidance value. These are tuned constants from cava's actual history;
   changing any of them changes the feel of the output and is out of scope.

### 4.3 Public API

No config struct, no builder — same pattern as `Kava` (section 6.1). `Analyzer::new()` takes only
what genuinely can't have a sane default (sample rate and channel count, since those describe the
actual audio being fed in, not a taste/tuning choice), and every other parameter is a runtime
setter with a documented default. This is a deliberate consistency choice: `Analyzer` and `Kava`
should feel like the same kind of object to configure, not two different patterns layered on top
of each other.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelCount { Mono, Stereo }

#[derive(Debug, thiserror::Error)]
pub enum AnalyzerError {
    #[error("number of bars must be at least 1")]
    InvalidBarCount,
    #[error("sample rate must be between 1 and 384000 Hz, got {0}")]
    InvalidSampleRate(u32),
    #[error("low_cutoff_hz ({low}) must be less than high_cutoff_hz ({high})")]
    InvalidCutoffOrder { low: f32, high: f32 },
    #[error("high_cutoff_hz ({high}) exceeds Nyquist frequency ({nyquist}) for sample rate {rate}")]
    CutoffExceedsNyquist { high: f32, nyquist: f32, rate: u32 },
    #[error("number of bars ({bars}) too high for FFT resolution at this sample rate (max {max})")]
    TooManyBars { bars: usize, max: usize },
}

pub struct Analyzer { /* private: ported cava_plan fields */ }

impl Analyzer {
    pub fn new(sample_rate: u32, channels: ChannelCount) -> Result<Self, AnalyzerError>;
    pub fn process(&mut self, samples: &[f32]) -> Option<Frame>;

    pub fn bars(&self) -> usize;
    pub fn sample_rate(&self) -> u32;
    pub fn channels(&self) -> ChannelCount;
    pub fn low_cutoff_hz(&self) -> f32;
    pub fn high_cutoff_hz(&self) -> f32;
    pub fn noise_reduction(&self) -> f64;
    pub fn autosens(&self) -> bool;
    pub fn gravity(&self) -> f64;
    pub fn integral(&self) -> f64;
    pub fn bass_cutoff_hz(&self) -> f32;

    pub fn set_noise_reduction(&mut self, value: f64);
    pub fn set_autosens(&mut self, enabled: bool);
    pub fn set_gravity(&mut self, value: f64);
    pub fn set_integral(&mut self, value: f64);
    pub fn set_bars(&mut self, bars: usize) -> Result<(), AnalyzerError>;
    pub fn set_cutoffs(&mut self, low_hz: f32, high_hz: f32) -> Result<(), AnalyzerError>;
    pub fn set_bass_cutoff(&mut self, hz: f32) -> Result<(), AnalyzerError>;
    pub fn set_format(&mut self, sample_rate: u32, channels: ChannelCount) -> Result<(), AnalyzerError>;
}
```

### 4.3.1 Encapsulation rule

No `pub` struct fields anywhere in stateful types. Every piece of state reachable only through
setters/getters. Exception: plain data-carrying output types `Frame` and `BandValue` have `pub` fields.

### 4.4 Sample format

C core uses `f64`. Public API uses `f32`. Convert to `f64` internally where ported math requires it.

### 4.5 Frame and BandValue

```rust
#[derive(Clone, Debug)]
pub struct Frame {
    pub bands: Vec<BandValue>,
    pub rms: f32,
    pub silent: bool,
    pub channels: ChannelCount,
    pub autosens_gain: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Channel { Left, Right }

impl Frame {
    pub fn channel_bands(&self, channel: Channel) -> &[BandValue];
}

#[derive(Clone, Copy, Debug)]
pub struct BandValue {
    pub freq_lo: f32,
    pub freq_hi: f32,
    pub value: f32,
    pub raw_magnitude: f32,
    pub value_db: f32,
    pub peak: f32,
    pub falling: bool,
}
```

## 5. kava-input: capture backends

### 5.1 The trait

```rust
pub trait AudioSource: Send {
    fn start(&mut self) -> Result<(), SourceError>;
    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError>;
    fn stop(&mut self);
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> ChannelCount;
    fn description(&self) -> String;
}

#[derive(Debug, thiserror::Error)]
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
```

### 5.2 Backends

| Backend | Feature flag | Crate | Notes |
|---|---|---|---|
| PipeWire | `pipewire` (default) | `pipewire` | Modern default |
| PulseAudio | `pulse` (default) | `libpulse-binding` + `libpulse-simple-binding` | Monitor source |
| ALSA | `alsa` (default) | `alsa` | Requires loopback device for output capture |
| JACK | `jack` (default) | `jack` | Pro-audio |
| FIFO | `fifo` (default) | std only | Named pipe |

### 5.3 Backend enum

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    PipeWire,
    Pulse,
    Alsa,
    Jack,
    Fifo(std::path::PathBuf),
}
```

## 6. kava-lib: facade crate

### 6.1 API

```rust
pub struct Kava { /* private */ }

#[derive(Debug, thiserror::Error)]
pub enum KavaError {
    #[error(transparent)]
    Source(#[from] kava_input::SourceError),
    #[error(transparent)]
    Analyzer(#[from] kava_core::AnalyzerError),
    #[error("kava is not running; call start() first")]
    NotRunning,
    #[error("kava is already running")]
    AlreadyRunning,
}

impl Kava {
    pub fn new(backend: Backend) -> Result<Self, KavaError>;
    pub fn stop(&mut self);
    pub fn start(&mut self) -> Result<(), KavaError>;
    pub fn latest_frame(&self) -> Frame;
    pub fn subscribe(&self) -> FrameReceiver;

    pub fn set_bars(&mut self, bars: usize) -> Result<(), KavaError>;
    pub fn set_cutoffs(&mut self, low_hz: f32, high_hz: f32) -> Result<(), KavaError>;
    pub fn set_bass_cutoff(&mut self, hz: f32) -> Result<(), KavaError>;
    pub fn set_noise_reduction(&mut self, value: f64);
    pub fn set_autosens(&mut self, enabled: bool);
    pub fn set_gravity(&mut self, value: f64);
    pub fn set_integral(&mut self, value: f64);
    pub fn set_backend(&mut self, backend: Backend) -> Result<(), KavaError>;

    pub fn bars(&self) -> usize;
    pub fn low_cutoff_hz(&self) -> f32;
    pub fn high_cutoff_hz(&self) -> f32;
    pub fn bass_cutoff_hz(&self) -> f32;
    pub fn noise_reduction(&self) -> f64;
    pub fn autosens(&self) -> bool;
    pub fn gravity(&self) -> f64;
    pub fn integral(&self) -> f64;
    pub fn backend(&self) -> &Backend;
    pub fn is_running(&self) -> bool;
    pub fn sample_rate(&self) -> u32;
    pub fn channels(&self) -> ChannelCount;
    pub fn last_error(&self) -> Option<KavaError>;
}
```

### 6.2 Threading model

Capture thread with ArcSwap<Frame> for lock-free reads, crossbeam bounded channel for commands.

### 6.3 FrameReceiver

```rust
pub struct FrameReceiver(crossbeam_channel::Receiver<Frame>);
impl FrameReceiver {
    pub fn recv(&self) -> Result<Frame, RecvError>;
    pub fn try_recv(&self) -> Result<Option<Frame>, RecvError>;
    pub fn iter(&self) -> impl Iterator<Item = Frame> + '_;
}
```

## 7. Parity testing

### 7.1 Harness

cc crate + bindgen, compile cavacore.c, generate FFI bindings, compare C and Rust outputs.

### 7.2 Required tests

- Pure silence
- 80 Hz sine (bass)
- 8000 Hz sine (treble)
- 50-10000 Hz sweep
- White noise at different amplitudes
- Loud→silence transition
- Mono and stereo
- Non-default bar count

Epsilon: 1e-6 relative tolerance.

## 8. Build order

1. Clone and read cavacore.c/h ✓
2. Set up parity test harness
3. Port kava-core
4. kava-input backends: FIFO, PipeWire, PulseAudio, ALSA, JACK
5. kava-lib facade
6. Integration example

## 9. Non-goals

- No metadata/MPRIS
- No macOS/Windows
- No raw FFT spectrum in Frame
- No backend auto-detection
- No async API
- No rendering code
