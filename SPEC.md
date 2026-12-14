# Kava: Project Specification

> Revision 2. The first revision described a library only, with rendering and MPRIS as non-goals.
> The project's product is now **kava-tui**, a modern, fully scriptable terminal visualizer. The
> library crates exist to serve it and stay usable on their own. "What changed and why" is listed
> in section 10.

## 1. What this project is

Kava is a Rust take on [cava](https://github.com/karlstav/cava) for Linux, in two layers:

1. **A faithful port of cava's DSP** (`kava-core`), plus capture backends (`kava-input`) and a small
   facade that ties them together the way cava's main loop does (`kava-lib`). The output must be
   numerically identical to cavacore, verified against the C code.
2. **kava-tui**: the terminal visualizer (binary `kava`). It is built on katatui and konfig
   (from `kono-utils`) and configured in Lua. Everything visible is scriptable: shape, direction,
   layout, colors, peaks, overlays, keys, and live reactions to audio and to the media player
   (MPRIS).

The DSP is not up for redesign: cava's tuned constants and edge cases are the reason to port
instead of reinvent. Everything around it is.

Linux only.

## 2. Reference material

```
git clone --depth 1 https://github.com/karlstav/cava.git ./cava-reference
```

* `cavacore.c` / `cavacore.h` — the DSP core. Read it in full before touching `kava-core`.
* `input/{pulse,alsa,jack,fifo,common}.c` — capture logic and sample scaling.
* `cava.c` — only for the main-loop behaviour kava-tui reproduces: samples-per-frame budgeting,
  sensitivity, monstercat/waves filters, stereo layout and mono mixing. Its CLI, INI parser and
  `output/` renderers are not ported.

## 3. Workspace layout

```
kava/                 # repo root, cargo workspace (Kono-o/kava)
├── kava-core/        # ported cavacore + cava's bar filters — pure DSP, no I/O
├── kava-input/       # AudioSource trait, backends, backend auto-detection
├── kava-lib/         # Kava facade: capture thread + cava-style frame pulling
├── kava-tui/         # the visualizer (binary: `kava`)
├── parity-tests/     # C-vs-Rust harness (source committed, build output ignored)
└── cava-reference/   # gitignored clone of cava
```

`kava-lib` is the crate library users depend on (the name `kava` is taken on crates.io).
`Cargo.lock` is committed because the workspace ships a binary.

`.gitignore` keeps out `/cava-reference/`, `/target/`, parity build artifacts and fixtures, and
editor cruft (`.idea/`, `.vscode/`, `*.swp`).

## 4. kava-core

### 4.1 Port rules

* `cava_init` and `cava_execute` are ported line by line, **keeping C's numeric semantics**,
  because they are part of the tuned behaviour:
  * integer division where C divides ints: `min_bandwidth = rate / FFTbassbufferSize`,
    `rate / 2` in the Nyquist check and relative cutoffs, `new_samples / channels` in the framerate
    estimate;
  * `float` (`f32`) where C computes in `float` (cutoff frequencies, relative cutoffs, the
    `frequency_constant` operands) and `double` where C uses `double`;
  * `int` (signed) for FFT bin indices, so the `lower - 1` arithmetic cannot underflow.
* FFTW is replaced by `realfft`; both compute the same unnormalized r2c transform.
* Constants are preserved: `1/2^28` EQ normalization, `^0.85` EQ boost, `0.028` fall step, the
  `66 / framerate` modifiers, 100 Hz bass split, the initial `framerate = 75`.
* Default `bass_cutoff` is 100 Hz and is the only init parameter cava hardcodes that kava exposes.
  `gravity` and `integral` are kava extensions: multipliers on `gravity_mod` and `integral_mod`
  that **default to 1.0**, so defaults are bit-for-bit cava.

### 4.2 Samples

Public input is interleaved `f32` normalized to `-1.0..=1.0`. The analyzer scales by 32768 before
the ported math, which matches cava's 16-bit path (`input/common.c` feeds int16 values unscaled).
`Analyzer::execute_raw(&[f64])` takes samples already on the int16 scale; it exists for the parity
harness.

### 4.3 API

`Analyzer::new(sample_rate, channels)` uses cava's defaults (32 bars, 50–10000 Hz, noise
reduction 0.77, autosens on); `Analyzer::with_config(Config)` takes everything at once. Every
parameter also has a setter, plus `set_config`. Changes to the band plan (bars, cutoffs, bass
cutoff, format) re-run the ported init and reset state; tuning changes keep it. Validation is
`cava_init`'s (bar count ≤ `fft/2 + 1`, cutoffs ≥ 1, low < high, high ≤ rate/2, rate in
1..=384000) plus finite, non-negative tuning values.

```rust
pub struct Frame {
    pub bars: Vec<f32>,        // bars × channels: all left bars, then all right (cava order)
    pub channels: ChannelCount,
    pub silent: bool,          // every new sample was exactly zero
    pub sensitivity: f64,      // autosens gain after this frame
}
impl Frame {
    pub fn left(&self) -> &[f32];
    pub fn right(&self) -> Option<&[f32]>;
    pub fn per_channel(&self) -> usize;
}
impl Analyzer {
    pub fn process(&mut self, samples: &[f32]) -> &Frame;   // reuses its buffers, no per-frame alloc
    pub fn band_edges(&self) -> &[f32];                     // cut_off_frequency, bars + 1 values
    pub fn sensitivity(&self) -> f64;
    pub fn framerate_estimate(&self) -> f64;
    #[doc(hidden)] pub fn process_raw(&mut self, samples: &[f64]) -> &[f64]; // parity harness
}
```

Output values are smoothed bar heights: `0..=1` with autosens, unbounded without. The first
revision's `BandValue` (dB, "peak", "falling", raw magnitude) is dropped: those fields either
duplicated internal smoothing state or were not well defined, and they forced an allocation per
band per frame. Peak caps and dB are display concerns and live in kava-tui.

One deliberate deviation: when a call delivers fewer samples than channels, cava divides by zero
in its framerate estimate and every later frame becomes NaN; kava skips the estimate for that
call instead.

### 4.4 Bar filters (`kava_core::filters`)

Pure functions over bar heights, ported from `cava.c`:

* `monstercat(bars, strength)` — `bars[m] = max(bars[z] / (strength*1.5)^d, bars[m])`.
* `waves(bars, height)` — divide by 1.25, then spread with `d²` falloff, using cava's
  `height / 912.76` normalizer for tall outputs.

Both operate on heights in display units, as cava does after scaling bars to the terminal.

## 5. kava-input

```rust
/// Opening starts the stream; dropping stops it (no half-initialized states).
pub trait AudioSource: Send {
    /// Interleaved, normalized f32 samples. Returns within READ_TIMEOUT (100 ms) even when no
    /// audio arrives (Ok(0)), so the capture thread can stop promptly.
    fn read(&mut self, buf: &mut [f32]) -> Result<usize, SourceError>;
    fn sample_rate(&self) -> u32;      // as negotiated
    fn channels(&self) -> ChannelCount;
    fn description(&self) -> &str;
    fn backend(&self) -> Backend;
}
pub fn open(cfg: &SourceConfig) -> Result<Box<dyn AudioSource>, SourceError>;
pub fn detect() -> Option<Backend>;
```

| Backend | Feature | Notes |
|---|---|---|
| PulseAudio | `pulse` (default) | Records `@DEFAULT_MONITOR@` (what is playing), not the default source (the microphone). Also serves PipeWire systems through pipewire-pulse. |
| ALSA | `alsa` (default) | Needs a loopback device for output capture, as in cava. |
| JACK | `jack` | Auto-connects to physical capture ports; lock-free handoff from the RT callback. |
| FIFO | `fifo` (default) | Named pipe of s16/s32/f32 LE (mpd's `fifo` output, `parec`, ...); opened read-write so a vanishing writer is not EOF. |
| Synthetic | always | Generated, real-time paced music-like signal for demos and tests (`kava --demo`). |

A native PipeWire backend is deferred: the Pulse API covers PipeWire desktops, and the native
bindings need `libpipewire` headers that not every build host has. The `Backend` enum keeps room
for it.

`Backend::Auto` resolves like cava does: Pulse if a server answers, then JACK if a server runs,
then ALSA if the loopback device exists. `kava_input::detect()` exposes the result.

## 6. kava-lib

### 6.1 Threading model

cava's own model: a capture thread pushes samples into a shared buffer; the **consumer** pulls
them once per displayed frame and runs the analyzer. That keeps cava's framerate-dependent
behaviour (autosens and smoothing adapt to how often `cava_execute` runs) and needs no extra
channels:

* `Kava::frame(framerate)` takes the samples accumulated since the last call, budgeted like
  cava's main loop (`samples_per_frame = rate / framerate`, with its underrun/overflow rules),
  runs the analyzer and returns `&Frame`.
* `Kava::waveform()` returns the most recent mono samples for oscilloscope displays.
* Settings are plain setters on `Kava`, applied before the next `frame()`.
* Capture errors are kept (`Kava::error()`) and the capture thread stops; `Kava::restart()`
  reopens the backend.
* Dropping `Kava` stops and joins the capture thread.

The first revision's `ArcSwap<Frame>` + crossbeam command channel + `subscribe()` is dropped: it
analyzed at capture rate rather than display rate (changing the feel), cloned frames for every
reader, and duplicated settings across threads.

## 7. kava-tui

### 7.1 Stack

* **katatui** (`lua` feature) for the terminal, loop, signals, debug bar and hot reload.
* **konfig** (`lua` + `kolor` features) for `~/.config/kava/config.lua` (a commented default is
  written on first run), the built-in `konfig.*` Lua helpers, and `konfig.color.*`.
* **kolor** for all color math (gradients in Oklab by default).
* **mpris** (D-Bus) on a background thread; the UI never blocks on D-Bus.

### 7.2 Configuration model

The config is a Lua file. Plain values (tables of options) configure kava; functions with
well-known names are hooks. Everything has a default, so an empty config works. Unknown keys are
reported (not silently ignored). Errors on reload keep the previous config running.

Option groups (full reference with defaults in the generated config and `kava --help-config`):

* `audio` — backend (`auto`, `pulse`, `alsa`, `jack`, `fifo`), source/device, rate, channels.
* `analysis` — cutoffs, noise reduction, autosens, sensitivity, gravity, integral, monstercat,
  waves, channel mode (`stereo`, `mono`, `left`, `right`), mono mix, reverse.
* `layout` — direction (`up`, `down`, `left`, `right`, `center` mirrored on the value axis),
  stereo arrangement (`mirror`, `split`, `overlay`), bar count or auto, bar width, spacing,
  margins, alignment, fill.
* `style` — shape (`bars` with ⅛-cell precision, `blocks`, `braille`, `dots`, `line`,
  `area`, `scope` oscilloscope, `radial`, `chars` with a user glyph ramp), colors (gradient
  stops), color mode (`vertical`, `horizontal`, `value`, `solid`, `cycle` over time), color
  space, background, bold/dim, peaks (hold time, gravity, glyph, color), radial and scope
  parameters.
* `overlay` — built-in now-playing line, clock and FPS widgets with position, format and colors.
* `keys` — key → built-in action name or Lua function.
* `general` — fps, idle fps after N seconds of silence, debug bar.
* `mpris` — enable, preferred player.

Settings are parsed by merging, in order: the full default tree, the config's values, command-line
flags, and live overrides from `kava.set`. Merging over the defaults keeps nested defaults intact
(`overlay.fps = { enabled = true }` keeps the widget's format). Hooks can live in the returned
table or as globals.

### 7.3 Hooks (all optional)

| Hook | Called | Purpose |
|---|---|---|
| `bar_color(bar)` | per bar, per frame | return a color for that bar (overrides color mode) |
| `bars(values, state)` | per frame | return a new list of bar values (custom filters, effects) |
| `widgets(state)` | per frame | return text items: strings or `{ text, position, x, y, fg, bg, bold, italic, dim }` (not `overlay`, which is the option section) |
| `on_frame(state)` | per frame | react to audio/time, e.g. `kava.set("style.colors", ...)` |
| `on_key(key)` | per key press | return `true` when handled |
| `on_track(track)` | when the MPRIS track changes | theming per track, notifications |
| `init(rt)`, `tick(rt)` | startup/reload, every tick | katatui's generic hooks |

`state` carries `bars`, `peaks`, `energy`, `bass`, `mid`, `treble`, `silent`, `time`, `dt`,
`width`, `height`, `fps` and `mpris` (track snapshot or `nil`). Hook errors appear in the debug
log and on screen; they never crash kava.

### 7.4 Lua API (read-only globals; their source is built into kava, not the config)

* `konfig.*` — generic helpers (math, easing, tables, strings, time, env, logging, `color.*`).
* `kava.*` — `set(path, value)`, `apply(table)`, `get(path?)`, `reset(path?)`, `action(name)`,
  `quit()`, `reload()`, `notify(text, secs)`, `toggle_debug()`, `size()`, `time()`, `dt()`, `fps()`,
  `energy()`, `bass()`, `mid()`, `treble()`, `beat()`, `silent()`, `sensitivity()`, `bars()`,
  `peaks()`, `frequencies()`, `source()`, `version()`; helpers: `themes`, `theme_names`,
  `theme(name)`, `presets`, `preset(name)`; `bar_color` factories `by_index`, `by_value`,
  `by_frequency`, `cycle`, `by_channel`, `flash_on_beat`; hook helpers `every(secs, fn)`,
  `on_beat(fn)`, `smoother(speed)`, `toggle(path)`, `cycle_option(path, list)`.
* `mpris.*` — `available()`, `player()`, `players()`, `select(pattern)`, `status()`, `track()`,
  `title()`, `artist()`, `album()`, `position()`, `length()`, `progress()`, `volume()`,
  `art_url()`, `shuffle()`, `loop_status()`, `error()`, `now_playing(fmt, fallback)`,
  `progress_bar(width)`; actions `play_pause()`, `play()`, `pause()`, `stop()`, `next()`,
  `previous()`, `seek(seconds)`, `set_position(seconds)`, `set_volume(v)`, `volume_up/down()`,
  `set_shuffle(on)`, `toggle_shuffle()`, `set_loop(mode)`, `cycle_loop()`.

Both globals are deep read-only proxies: assigning to them raises an error naming the table,
and the helper source is compiled into the binary rather than copied into the config.

### 7.5 Rendering

All shapes draw into one cell grid with per-cell glyph, foreground, background and modifiers.
Shapes needing sub-cell precision use either eighth blocks (axis-aligned, with the reverse-video
trick for top/right-anchored growth) or a braille canvas (2×4 dots per cell). Directions are a
coordinate transform, so every shape works in every direction it makes sense for. Colors are
resolved per cell from the color mode, or per bar from `bar_color`.

## 8. Testing

* **Parity**: compile `cavacore.c` (cc + bindgen + fftw3), feed identical int16-scale `f64`
  input to both, compare every bar of every frame at 1e-6 relative tolerance (absolute 1e-9 near
  zero). Cases: silence (mono/stereo), 80 Hz, 8 kHz, 50–10000 Hz sweep, white noise at several
  amplitudes, loud→silence, stereo, autosens off, non-default bars and cutoffs, odd sample rates,
  variable chunk sizes. FFTW's planner is not thread-safe, so the harness serializes C calls.
* Unit tests for filters, layout math, renderers (snapshot grids), color modes, config parsing,
  and the Lua API.
* An end-to-end run of the binary in a pseudo-terminal fed by the synthetic backend: every
  shape and direction, key actions, Lua hooks, live reload (good and broken), resize, signals.

## 9. Non-goals

* macOS/Windows.
* GPU/SDL output (the terminal is the target).
* A raw FFT spectrum in `Frame`.

## 10. Changes from revision 1

| Revision 1 | Now | Why |
|---|---|---|
| Library only; rendering and MPRIS out of scope | kava-tui is the product; MPRIS and rendering in scope | The point of the project is a better cava. |
| "Port line by line" without numeric rules | Explicit int/float semantics | Float math where C uses integer division changes band plans. |
| `gravity`/`integral` with gravity default 1.5 | Extensions, both default 1.0 | Non-identity defaults made the port diverge from cava. |
| `BandValue` with dB/peak/falling | `Frame { bars }` + `band_edges()` | Ill-defined fields, per-band allocation. |
| ArcSwap + crossbeam, analysis on capture thread | Consumer pulls per frame (cava's model) | Matches cava's framerate-dependent feel, simpler. |
| PipeWire native backend (default) | Deferred; Pulse covers PipeWire | Bindings unbuildable without headers; old code recorded nothing. |
| Pulse default source | `@DEFAULT_MONITOR@` | The default source is the microphone. |
| No auto-detection | `Backend::Auto` | A TUI needs to just work, as cava does. |
| Parity at 1e-6 with parallel tests | Same tolerance, serialized FFTW | Parallel FFTW planning corrupts the heap. |
