# kava

A modern, fully scriptable terminal audio visualizer for Linux, built on a faithful Rust port of
[cava](https://github.com/karlstav/cava)'s DSP.

- **cava's feel, verified**: the analysis core matches `cavacore.c` to within 1e-6 on every bar
  of every frame (see `parity-tests`).
- **Nine shapes** (bars with ⅛-cell precision, blocks, braille, dots, line, area, oscilloscope,
  radial, custom glyph ramps) in **six directions** (up, down, left, right, center, center-sideways).
- **Configured in Lua**, live-reloaded: every option, plus hooks that run every frame
  (`bar_color`, `bars`, `on_frame`, `widgets`, `on_key`, `on_track`).
- **Media player integration (MPRIS)**: now-playing overlay, track-change hooks, and playback
  control from keys or Lua.
- Built-in, read-only Lua helpers: `konfig.*` (generic), `konfig.color.*`, `kava.*`, `mpris.*`.

```sh
kava                 # visualize what's playing (PulseAudio / PipeWire)
kava --demo          # built-in demo signal, no audio needed
kava -s radial -t aurora
kava --list themes   # also: backends, shapes, actions, keys
kava --print-config  # the default config, fully commented
kava --check         # validate your config
```

## Install

```sh
# Debian/Ubuntu build deps (pick the backends you want)
sudo apt install libpulse-dev libasound2-dev libdbus-1-dev pkg-config
cargo install --path kava-tui           # add --features jack for JACK (needs libjack-dev)
```

The config lives at `~/.config/kava/config.lua` (written on first run; `config.toml` works too
for plain options). Save it and kava reloads; a broken edit keeps the previous config running.

## Configure

```lua
return konfig.merge(kava.presets.radial, {
   style = { theme = "catppuccin", peaks = { enabled = true } },
   keys = { x = function() kava.preset("scope") end },

   -- color bars by frequency
   bar_color = kava.by_frequency({ "#f38ba8", "#fab387", "#a6e3a1", "#89b4fa" }),

   -- announce songs
   on_track = function(track)
      if track then kava.notify("♪ " .. track.title, 3) end
   end,

   widgets = function(state)
      return { { text = mpris.now_playing(" {artist} — {title} "), position = "bottom", bold = true } }
   end,
})
```

Run `kava --print-config` for every option and hook, and see [SPEC.md](SPEC.md) for the full
Lua API.

## Keys

`q` quit · `r` reload · `h` help · `s`/`S` shape · `c`/`C` theme · `d`/`D` direction · `m` stereo
layout · `M` channels · `↑`/`↓` sensitivity · `a` autosens · `p` peaks · `o` overlay · `f` fps ·
`w` waves · `g` monstercat · `+`/`-` bar width · `[`/`]` spacing · `space` play/pause · `n`/`b`
next/previous track · `←`/`→` seek · `F12` debug bar. Rebind or unbind any of them in `keys`.

## Crates

| crate | |
|---|---|
| `kava-core` | the cava DSP port, plus cava's monstercat/waves filters; no I/O |
| `kava-input` | capture: PulseAudio (monitor of the default output), ALSA, JACK, FIFO, synthetic |
| `kava-lib` (`kava`) | capture thread + per-frame analysis, cava's frame budgeting |
| `kava-tui` | the `kava` binary, built on [kono-utils](https://github.com/Kono-o) (katatui, konfig, kolor) |
| `parity-tests` | compiles `cavacore.c` and compares outputs |

```sh
git clone --depth 1 https://github.com/karlstav/cava.git cava-reference   # for parity tests (needs libfftw3-dev)
cargo test --workspace
```

## License

MIT
