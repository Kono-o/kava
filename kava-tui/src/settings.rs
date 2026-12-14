//! Every option kava understands, with defaults. Parsed from the config's value table (plus
//! live overrides from `kava.set`) and compiled into [`Look`] for rendering.

use std::collections::BTreeMap;

use katatui::konfig::{Table, Value};
use kava::{AnalyzerConfig, Backend, ChannelCount, SampleFormat, SourceConfig};
use kolor::{GradientColorSpace, RGB};
use serde::{Deserialize, Serialize};

use crate::themes;

/// The whole option tree. Section structs reject unknown keys so typos are reported.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Settings {
   pub general: General,
   pub audio: Audio,
   pub analysis: Analysis,
   pub layout: Layout,
   pub style: Style,
   pub overlay: Overlay,
   pub mpris: MprisOptions,
   /// Key -> built-in action name. (Lua functions in `keys` are looked up directly.)
   #[serde(skip_serializing)]
   pub keys: BTreeMap<String, KeyBinding>,
}

/// A `keys` entry: an action name, or `false` to unbind a default.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum KeyBinding {
   Action(String),
   Off(bool),
   /// Anything else (e.g. a table); functions never reach serde.
   Other(Value),
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct General {
   /// Frames per second.
   pub fps: u32,
   /// Drop to `idle_fps` after this many seconds of silence (0 = never).
   pub idle_after: f64,
   pub idle_fps: u32,
   /// Start with katatui's debug bar.
   pub debug: bool,
}

impl Default for General {
   fn default() -> Self {
      Self { fps: 60, idle_after: 10.0, idle_fps: 5, debug: false }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Audio {
   /// auto, pulse, alsa, jack, fifo, synthetic.
   pub backend: String,
   /// Backend device/source/path; empty for the default.
   pub device: String,
   pub sample_rate: u32,
   /// 1 or 2.
   pub channels: u8,
   /// FIFO sample format: s16, s32, f32.
   pub fifo_format: String,
}

impl Default for Audio {
   fn default() -> Self {
      Self { backend: "auto".into(), device: String::new(), sample_rate: 44_100, channels: 2, fifo_format: "s16".into() }
   }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChannelMode {
   /// Both channels, arranged by `layout.stereo`.
   #[default]
   Stereo,
   /// Average of both channels.
   Mono,
   Left,
   Right,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Analysis {
   /// Total bars; 0 = as many as fit (`layout.bar_width` + `layout.spacing`).
   pub bars: usize,
   pub low_cutoff: u32,
   pub high_cutoff: u32,
   pub bass_cutoff: u32,
   /// cava's smoothing, 0..1.
   pub noise_reduction: f64,
   pub autosens: bool,
   /// Gain applied after analysis (cava's `sensitivity / 100`).
   pub sensitivity: f64,
   pub gravity: f64,
   pub integral: f64,
   /// cava's monstercat smoothing strength (0 = off, 1..=3 typical).
   pub monstercat: f64,
   /// cava's waves smoothing (replaces monstercat).
   pub waves: bool,
   pub channels: ChannelMode,
   /// Reverse the bar order.
   pub reverse: bool,
}

impl Default for Analysis {
   fn default() -> Self {
      let c = AnalyzerConfig::default();
      Self {
         bars: 0,
         low_cutoff: c.low_cutoff,
         high_cutoff: c.high_cutoff,
         bass_cutoff: c.bass_cutoff,
         noise_reduction: c.noise_reduction,
         autosens: true,
         sensitivity: 1.0,
         gravity: 1.0,
         integral: 1.0,
         monstercat: 0.0,
         waves: false,
         channels: ChannelMode::Stereo,
         reverse: false,
      }
   }
}

/// Which way bars grow.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
   #[default]
   Up,
   Down,
   Left,
   Right,
   /// Up and down from a horizontal center line.
   Center,
   /// Left and right from a vertical center line.
   CenterSideways,
}

impl Direction {
   pub const ALL: [Direction; 6] =
      [Self::Up, Self::Down, Self::Left, Self::Right, Self::Center, Self::CenterSideways];

   /// Bars are laid out along x (and grow along y).
   pub fn horizontal(self) -> bool {
      matches!(self, Self::Up | Self::Down | Self::Center)
   }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StereoLayout {
   /// Left channel mirrored on the first half (bass in the middle), right on the second.
   #[default]
   Mirror,
   /// Left then right, both low to high.
   Split,
   /// Mirror with the bass on the outside.
   Outside,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Align {
   Start,
   #[default]
   Center,
   End,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Margin {
   pub top: u16,
   pub bottom: u16,
   pub left: u16,
   pub right: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Layout {
   pub direction: Direction,
   pub stereo: StereoLayout,
   /// Bar thickness, in cells (dots for braille-based shapes).
   pub bar_width: u16,
   /// Gap between bars, same unit.
   pub spacing: u16,
   pub margin: Margin,
   /// Where the bars sit when they don't fill the screen.
   pub align: Align,
   /// Stretch bars to use the leftover space.
   pub fill: bool,
}

impl Default for Layout {
   fn default() -> Self {
      Self {
         direction: Direction::Up,
         stereo: StereoLayout::Mirror,
         bar_width: 2,
         spacing: 1,
         margin: Margin::default(),
         align: Align::Center,
         fill: false,
      }
   }
}

/// How bars are drawn.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
   /// Solid bars with eighth-cell precision.
   #[default]
   Bars,
   /// Whole-cell segments with gaps (an LED meter).
   Blocks,
   /// Bars on a 2x4 braille dot grid.
   Braille,
   /// A glyph at the top of each bar.
   Dots,
   /// A braille line through the bar tops.
   Line,
   /// The line, filled underneath.
   Area,
   /// Oscilloscope of the raw waveform.
   Scope,
   /// Bars radiating from a circle.
   Radial,
   /// Bars built from a user glyph ramp (`style.chars.ramp`).
   Chars,
}

impl Shape {
   pub const ALL: [Shape; 9] = [
      Self::Bars,
      Self::Blocks,
      Self::Braille,
      Self::Dots,
      Self::Line,
      Self::Area,
      Self::Scope,
      Self::Radial,
      Self::Chars,
   ];

   /// Drawn on the braille dot grid.
   pub fn dotted(self) -> bool {
      matches!(self, Self::Braille | Self::Line | Self::Area | Self::Scope | Self::Radial)
   }

   pub fn name(self) -> &'static str {
      match self {
         Self::Bars => "bars",
         Self::Blocks => "blocks",
         Self::Braille => "braille",
         Self::Dots => "dots",
         Self::Line => "line",
         Self::Area => "area",
         Self::Scope => "scope",
         Self::Radial => "radial",
         Self::Chars => "chars",
      }
   }
}

/// How colors are picked from the gradient.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
   /// By height within the bar (cava's gradient).
   #[default]
   Vertical,
   /// By bar position.
   Horizontal,
   /// By the bar's value: louder bars get later colors.
   Value,
   /// The first color only.
   Solid,
   /// Horizontal, scrolling over time (`style.cycle_speed`).
   Cycle,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColorSpace {
   #[default]
   Oklab,
   Rgb,
   Linear,
   Hsv,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Peaks {
   pub enabled: bool,
   /// Seconds a peak stays before falling.
   pub hold: f64,
   /// Fall acceleration, in screen heights per second².
   pub gravity: f64,
   /// Glyph; empty picks one per direction.
   pub glyph: String,
   /// Color; empty uses the bar's color.
   pub color: String,
}

impl Default for Peaks {
   fn default() -> Self {
      Self { enabled: false, hold: 0.5, gravity: 3.0, glyph: String::new(), color: String::new() }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Blocks {
   /// Cells per segment.
   pub size: u16,
   /// Empty cells between segments.
   pub gap: u16,
   pub glyph: String,
}

impl Default for Blocks {
   fn default() -> Self {
      Self { size: 1, gap: 1, glyph: "█".into() }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Chars {
   /// Glyphs from faint to full; the last fills whole cells, the rest draw the bar tip.
   pub ramp: String,
}

impl Default for Chars {
   fn default() -> Self {
      Self { ramp: " .:-=+*#%@".into() }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Dots {
   pub glyph: String,
   /// Also draw a faint stem below the dot with this glyph (empty = none).
   pub stem: String,
}

impl Default for Dots {
   fn default() -> Self {
      Self { glyph: "●".into(), stem: String::new() }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Radial {
   /// Inner radius as a fraction of the outer radius.
   pub inner: f64,
   /// Rotation in degrees (0 = first bar at the top).
   pub rotation: f64,
   /// Degrees per second of continuous spin.
   pub spin: f64,
   /// Bar thickness as a fraction of its angular slot.
   pub thickness: f64,
   /// Draw the inner circle.
   pub circle: bool,
   /// Number of bars when `analysis.bars` is 0.
   pub bars: usize,
}

impl Default for Radial {
   fn default() -> Self {
      Self { inner: 0.35, rotation: 0.0, spin: 0.0, thickness: 0.6, circle: true, bars: 96 }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Scope {
   pub gain: f64,
   /// Fill between the trace and the center line.
   pub fill: bool,
   /// Use autosens-like normalization of the waveform.
   pub normalize: bool,
}

impl Default for Scope {
   fn default() -> Self {
      Self { gain: 1.0, fill: false, normalize: true }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
   pub shape: Shape,
   /// Named color theme (see `kava --list-themes`); used when `colors` is empty.
   pub theme: String,
   /// Gradient stops (hex or palette names). Overrides `theme`.
   #[serde(deserialize_with = "list")]
   pub colors: Vec<String>,
   pub color_mode: ColorMode,
   pub color_space: ColorSpace,
   /// Gradient turns per second in `cycle` mode.
   pub cycle_speed: f64,
   /// Background color; empty or "none" keeps the terminal's.
   pub background: String,
   pub bold: bool,
   pub peaks: Peaks,
   pub blocks: Blocks,
   pub chars: Chars,
   pub dots: Dots,
   pub radial: Radial,
   pub scope: Scope,
}

impl Default for Style {
   fn default() -> Self {
      Self {
         shape: Shape::Bars,
         theme: "ember".into(),
         colors: Vec::new(),
         color_mode: ColorMode::Vertical,
         color_space: ColorSpace::Oklab,
         cycle_speed: 0.1,
         background: String::new(),
         bold: false,
         peaks: Peaks::default(),
         blocks: Blocks::default(),
         chars: Chars::default(),
         dots: Dots::default(),
         radial: Radial::default(),
         scope: Scope::default(),
      }
   }
}

/// Where an overlay item is anchored.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
   #[default]
   TopLeft,
   Top,
   TopRight,
   Left,
   Center,
   Right,
   BottomLeft,
   Bottom,
   BottomRight,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Widget {
   pub enabled: bool,
   pub position: Anchor,
   /// `konfig.fmt` template; fields depend on the widget.
   pub format: String,
   pub fg: String,
   pub bg: String,
   pub bold: bool,
   pub x: i32,
   pub y: i32,
}

impl Widget {
   fn new(enabled: bool, position: Anchor, format: &str) -> Self {
      Self {
         enabled,
         position,
         format: format.into(),
         fg: String::new(),
         bg: String::new(),
         bold: false,
         x: 0,
         y: 0,
      }
   }
}

impl Default for Widget {
   fn default() -> Self {
      Self::new(false, Anchor::TopLeft, "")
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Overlay {
   /// Master switch (toggled with `o`).
   pub enabled: bool,
   /// `{artist}`, `{title}`, `{album}`, `{status}`, `{position}`, `{length}`, `{player}`.
   pub now_playing: Widget,
   /// `{fps}`.
   pub fps: Widget,
   /// Messages from `kava.notify` and key actions. `format` is unused.
   pub notifications: Widget,
}

impl Default for Overlay {
   fn default() -> Self {
      let mut now_playing = Widget::new(true, Anchor::TopLeft, " {status_icon} {artist} — {title} ");
      now_playing.bold = true;
      Self {
         enabled: true,
         now_playing,
         fps: Widget::new(false, Anchor::TopRight, " {fps} fps "),
         notifications: Widget::new(true, Anchor::Bottom, ""),
      }
   }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct MprisOptions {
   pub enabled: bool,
   /// Prefer players whose name contains this (e.g. "spotify"); empty = most recently active.
   pub player: String,
}

impl Default for MprisOptions {
   fn default() -> Self {
      Self { enabled: true, player: String::new() }
   }
}

/// A list that may arrive as `{}` from Lua (an empty table has no array/map distinction).
fn list<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
   #[derive(Deserialize)]
   #[serde(untagged)]
   enum Either<T> {
      List(Vec<T>),
      Empty(BTreeMap<String, Value>),
   }
   match Either::deserialize(d)? {
      Either::List(v) => Ok(v),
      Either::Empty(m) if m.is_empty() => Ok(Vec::new()),
      Either::Empty(_) => Err(serde::de::Error::custom("expected a list")),
   }
}

/// Lua arithmetic yields floats (`120 / 2 == 60.0`); accept whole floats where integers are
/// expected.
fn normalize(v: &mut Value) {
   match v {
      Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => *v = Value::Integer(*f as i64),
      Value::Array(a) => a.iter_mut().for_each(normalize),
      Value::Table(t) => t.iter_mut().for_each(|(_, v)| normalize(v)),
      _ => {}
   }
}

/// Deep-merge `over` into `base`.
pub fn merge(base: &mut Table, over: &Table) {
   for (k, v) in over {
      match (base.get_mut(k), v) {
         (Some(Value::Table(b)), Value::Table(o)) => merge(b, o),
         _ => {
            base.insert(k.clone(), v.clone());
         }
      }
   }
}

impl Settings {
   /// Parse from the config's table merged with overrides.
   pub fn from_tables(config: &Table, overrides: &Table) -> Result<Self, String> {
      // Start from the full default tree so nested sections keep their own defaults
      // (`overlay.fps = { enabled = true }` must not lose the fps widget's format).
      let mut t = Settings::default().to_table();
      merge(&mut t, config);
      merge(&mut t, overrides);
      // Only known sections take part; other top-level values are the config's own variables.
      const SECTIONS: [&str; 8] = ["general", "audio", "analysis", "layout", "style", "overlay", "mpris", "keys"];
      t.retain(|k, _| SECTIONS.contains(&k));
      let mut v = Value::Table(t);
      normalize(&mut v);
      v.try_into::<Settings>().map_err(|e| e.to_string().trim().to_string())
   }

   /// As a value table (for `kava.get`).
   pub fn to_table(&self) -> Table {
      match Value::try_from(self) {
         Ok(Value::Table(t)) => t,
         _ => Table::new(),
      }
   }

   /// What to open.
   pub fn source(&self) -> Result<SourceConfig, String> {
      Ok(SourceConfig {
         backend: self.audio.backend.parse::<Backend>()?,
         device: Some(self.audio.device.clone()).filter(|d| !d.is_empty()),
         sample_rate: self.audio.sample_rate,
         channels: ChannelCount::from_count(self.audio.channels as usize)
            .ok_or_else(|| format!("audio.channels must be 1 or 2, got {}", self.audio.channels))?,
         fifo_format: self.audio.fifo_format.parse::<SampleFormat>()?,
      })
   }

   /// Analyzer settings for `bars_per_channel`.
   pub fn analyzer(&self, bars_per_channel: usize) -> AnalyzerConfig {
      let a = &self.analysis;
      AnalyzerConfig {
         bars: bars_per_channel.max(1),
         low_cutoff: a.low_cutoff,
         high_cutoff: a.high_cutoff,
         bass_cutoff: a.bass_cutoff,
         autosens: a.autosens,
         noise_reduction: a.noise_reduction,
         gravity: a.gravity,
         integral: a.integral,
         ..AnalyzerConfig::default()
      }
   }

   /// Colors, background and other derived values, parsed once per settings change.
   pub fn compile(&self) -> Result<Look, String> {
      let parse = |c: &str| -> Result<RGB, String> { parse_color(c).ok_or_else(|| format!("bad color `{c}`")) };
      let optional = |c: &str| -> Result<Option<RGB>, String> {
         let c = c.trim();
         if c.is_empty() || c.eq_ignore_ascii_case("none") || c.eq_ignore_ascii_case("reset") {
            Ok(None)
         } else {
            parse(c).map(Some)
         }
      };
      let colors: Vec<RGB> = if self.style.colors.is_empty() {
         let theme = themes::get(&self.style.theme)
            .ok_or_else(|| format!("unknown theme `{}` (try: {})", self.style.theme, themes::names().join(", ")))?;
         theme.colors.iter().map(|c| parse(c)).collect::<Result<_, _>>()?
      } else {
         self.style.colors.iter().map(|c| parse(c)).collect::<Result<_, _>>()?
      };
      let background = if self.style.background.is_empty() && self.style.colors.is_empty() {
         themes::get(&self.style.theme).and_then(|t| t.background).map(parse).transpose()?
      } else {
         optional(&self.style.background)?
      };
      let space = match self.style.color_space {
         ColorSpace::Oklab => GradientColorSpace::Oklab,
         ColorSpace::Rgb => GradientColorSpace::Rgb,
         ColorSpace::Linear => GradientColorSpace::LinearRgb,
         ColorSpace::Hsv => GradientColorSpace::Hsv,
      };
      let widget = |w: &Widget| -> Result<WidgetLook, String> { Ok(WidgetLook { fg: optional(&w.fg)?, bg: optional(&w.bg)? }) };
      Ok(Look {
         palette: Palette::new(&colors, space),
         background,
         peak_color: optional(&self.style.peaks.color)?,
         now_playing: widget(&self.overlay.now_playing)?,
         fps: widget(&self.overlay.fps)?,
         notifications: widget(&self.overlay.notifications)?,
      })
   }
}

/// Hex or a kolor palette name.
pub fn parse_color(c: &str) -> Option<RGB> {
   let c = c.trim();
   kolor::palette::by_name(c).map(|c| c.to_rgb()).or_else(|| RGB::from_hex(c).ok())
}

/// A precomputed gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
   lut: Vec<RGB>,
   /// Same gradient closed into a loop, for cycling.
   ring: Vec<RGB>,
}

const LUT: usize = 256;

impl Palette {
   pub fn new(colors: &[RGB], space: GradientColorSpace) -> Self {
      let colors: Vec<_> = if colors.is_empty() { vec![RGB::WHITE] } else { colors.to_vec() };
      let lut = kolor::Gradient::from_colors(&colors).with_color_space(space).sample_n(LUT);
      let mut looped = colors.clone();
      looped.push(colors[0]);
      let ring = kolor::Gradient::from_colors(&looped).with_color_space(space).sample_n(LUT);
      Self { lut: lut.into_iter().map(|c| c.to_rgb()).collect(), ring: ring.into_iter().map(|c| c.to_rgb()).collect() }
   }

   pub fn at(&self, t: f32) -> RGB {
      let i = (t.clamp(0.0, 1.0) * (LUT - 1) as f32).round() as usize;
      self.lut[i]
   }

   pub fn cyclic(&self, t: f32) -> RGB {
      let i = (t.rem_euclid(1.0) * (LUT - 1) as f32).round() as usize;
      self.ring[i]
   }

   pub fn first(&self) -> RGB {
      self.lut[0]
   }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WidgetLook {
   pub fg: Option<RGB>,
   pub bg: Option<RGB>,
}

/// Parsed colors.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
   pub palette: Palette,
   pub background: Option<RGB>,
   pub peak_color: Option<RGB>,
   pub now_playing: WidgetLook,
   pub fps: WidgetLook,
   pub notifications: WidgetLook,
}

#[cfg(test)]
mod tests {
   use super::*;

   fn table(src: &str) -> Table {
      src.parse::<Table>().unwrap()
   }

   #[test]
   fn defaults_compile() {
      let s = Settings::from_tables(&Table::new(), &Table::new()).unwrap();
      assert_eq!(s, Settings::default());
      s.compile().unwrap();
      s.source().unwrap();
   }

   #[test]
   fn overrides_merge_and_whole_floats_pass() {
      let cfg = table("[general]\nfps = 30.0\n[style]\nshape = 'radial'\nmy_var = 1\n");
      let err = Settings::from_tables(&cfg, &Table::new()).unwrap_err();
      assert!(err.contains("my_var"), "{err}");
      let cfg = table("helper = 5\n[general]\nfps = 30.0\n[style]\nshape = 'radial'\n");
      let over = table("[style]\ncolors = ['#ff0000', 'teal']\n");
      let s = Settings::from_tables(&cfg, &over).unwrap();
      assert_eq!(s.general.fps, 30);
      assert_eq!(s.style.shape, Shape::Radial);
      assert_eq!(s.style.colors.len(), 2);
      s.compile().unwrap();
   }

   #[test]
   fn bad_values_are_reported() {
      let e = Settings::from_tables(&table("[layout]\ndirection = 'sideways'\n"), &Table::new()).unwrap_err();
      assert!(e.contains("sideways"), "{e}");
      let s = Settings::from_tables(&table("[style]\ncolors = ['nope']\n"), &Table::new()).unwrap();
      assert!(s.compile().unwrap_err().contains("nope"));
      let s = Settings::from_tables(&table("[audio]\nbackend = 'x'\n"), &Table::new()).unwrap();
      assert!(s.source().is_err());
   }

   #[test]
   fn nested_sections_keep_their_defaults() {
      let s = Settings::from_tables(&table("[overlay.fps]\nenabled = true\n"), &Table::new()).unwrap();
      assert!(s.overlay.fps.enabled);
      assert_eq!(s.overlay.fps.format, Overlay::default().fps.format);
      assert_eq!(s.overlay.fps.position, Anchor::TopRight);
   }

   #[test]
   fn empty_lua_table_is_an_empty_list() {
      let s = Settings::from_tables(&table("[style]\ncolors = {}\n"), &Table::new()).unwrap();
      assert!(s.style.colors.is_empty());
      assert!(Settings::from_tables(&table("[style.colors]\na = 1\n"), &Table::new()).is_err());
   }

   #[test]
   fn round_trip_table() {
      let s = Settings::default();
      let t = s.to_table();
      assert_eq!(Settings::from_tables(&t, &Table::new()).unwrap(), s);
   }
}
