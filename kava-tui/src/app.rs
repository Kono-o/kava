//! The katatui app: analysis and Lua hooks in `tick`, drawing in `render`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use katatui::crossterm::event::{Event, KeyEventKind};
use katatui::konfig::mlua::{self, Value as LuaValue};
use katatui::konfig::{Konfig, KonfigBuilder, Table, Value};
use katatui::ratatui::Frame;
use katatui::{App, AppResult, Context, Settings as LoopSettings};
use kava::Kava;
use kolor::RGB;

use crate::geometry::Geometry;
use crate::keys;
use crate::lua_api::{self, Live, Request, Shared, lock};
use crate::media::{Command, Media, Track};
use crate::pipeline::Pipeline;
use crate::render::{self, OverlayItem, Scene};
use crate::settings::{
   Anchor, ChannelMode, Direction, Look, Settings, Shape, StereoLayout, Widget, WidgetLook, parse_color,
};
use crate::themes;

pub const DEFAULT_CONFIG: &str = include_str!("../lua/default_config.lua");
const RETRY: Duration = Duration::from_secs(3);
const NOTIFY_LIMIT: usize = 4;

/// Process-wide state the static `App` hooks need.
pub struct Globals {
   pub shared: Shared,
   pub media: Media,
   /// Values from the command line, merged over the config.
   pub cli: Table,
   pub config_path: Option<PathBuf>,
   pub debug: bool,
}

pub static GLOBALS: OnceLock<Globals> = OnceLock::new();

/// The config loader: `config.lua` (written on first run) or `config.toml`, with the kava and
/// mpris Lua APIs installed.
pub fn builder(g: &Globals) -> KonfigBuilder {
   let (shared, media) = (g.shared.clone(), g.media.clone());
   let b = match &g.config_path {
      Some(p) => {
         let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), PathBuf::from);
         Konfig::builder("kava").dir(dir).file(p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
      }
      None => Konfig::builder("kava").default_file("config.lua", DEFAULT_CONFIG).file("config.toml"),
   };
   b.capture_print(true).lua_setup(move |lua| lua_api::install(lua, &shared, &media))
}

/// Settings from a loaded config plus CLI values and live overrides.
pub fn settings_for(cfg: Option<&Konfig>, cli: &Table, overrides: &Table) -> Result<(Settings, Look), String> {
   let mut over = cli.clone();
   crate::settings::merge(&mut over, overrides);
   let base = cfg.map(|c| c.table().clone()).unwrap_or_default();
   let s = Settings::from_tables(&base, &over)?;
   let look = s.compile()?;
   s.source()?;
   Ok((s, look))
}

pub struct KavaApp {
   g: &'static Globals,
   settings: Settings,
   look: Look,
   good_overrides: Table,
   kava: Option<Kava>,
   audio_error: Option<String>,
   retry_at: Instant,
   geo: Geometry,
   pipe: Pipeline,
   bar_colors: Vec<Option<RGB>>,
   color_cache: HashMap<String, Option<RGB>>,
   wave: Vec<f32>,
   scope_norm: f32,
   overlay: Vec<OverlayItem>,
   notices: Vec<(String, Instant)>,
   start: Instant,
   last: Instant,
   time: f64,
   dt: f64,
   silent_for: f64,
   fps: u32,
   track_key: Option<String>,
   track: Option<Track>,
   errors: HashMap<String, Instant>,
}

impl KavaApp {
   fn set(&self, path: &str, value: Option<Value>) {
      let mut b = lock(&self.g.shared);
      lua_api::set_path(&mut b.overrides, path, value);
      b.dirty = true;
   }

   fn set_enum<T: serde::Serialize>(&self, path: &str, v: T) {
      self.set(path, Value::try_from(v).ok());
   }

   fn notify(&mut self, text: impl Into<String>, secs: f64) {
      self.notices.push((text.into(), Instant::now() + Duration::from_secs_f64(secs.clamp(0.1, 600.0))));
      let n = self.notices.len();
      if n > NOTIFY_LIMIT {
         self.notices.drain(..n - NOTIFY_LIMIT);
      }
   }

   /// Log an error (full text in the debug log, its first line on screen), at most once every
   /// few seconds per message.
   fn error(&mut self, ctx: &mut Context, msg: String) {
      let now = Instant::now();
      if self.errors.get(&msg).is_some_and(|t| now.duration_since(*t) < Duration::from_secs(5)) {
         return;
      }
      self.errors.insert(msg.clone(), now);
      if self.errors.len() > 64 {
         self.errors.retain(|_, t| now.duration_since(*t) < Duration::from_secs(5));
      }
      self.notify(format!("⚠ {}", short(&msg)), 5.0);
      ctx.error(msg);
   }

   fn stereo(&self) -> bool {
      Pipeline::wants_stereo(&self.settings)
         && self.kava.as_ref().is_none_or(|k| k.source().channels == kava::ChannelCount::Stereo)
   }

   fn open_audio(&mut self) {
      self.kava = None;
      let result = self.settings.source().map_err(|e| e.to_string()).and_then(|src| {
         Kava::open(src, self.settings.analyzer(self.geo.per_channel(self.stereo()))).map_err(|e| e.to_string())
      });
      match result {
         Ok(k) => {
            lock(&self.g.shared).live.source = k.source().description.clone();
            self.kava = Some(k);
            self.audio_error = None;
         }
         Err(e) => {
            self.audio_error = Some(e);
            self.retry_at = Instant::now() + RETRY;
         }
      }
   }

   fn ensure_audio(&mut self) {
      if let Some(k) = &self.kava
         && !k.is_running()
      {
         self.audio_error = Some(k.error().map_or_else(|| "capture stopped".to_string(), |e| e.to_string()));
         self.kava = None;
         self.retry_at = Instant::now() + RETRY;
      }
      if self.kava.is_none() && Instant::now() >= self.retry_at {
         self.open_audio();
      }
   }

   /// Re-parse settings after `kava.set`, a key action or a reload.
   fn rebuild(&mut self, ctx: &mut Context) {
      let overrides = {
         let mut b = lock(&self.g.shared);
         b.dirty = false;
         b.overrides.clone()
      };
      match settings_for(ctx.config(), &self.g.cli, &overrides) {
         Ok((s, look)) => self.apply(ctx, s, look, overrides),
         Err(e) => {
            lock(&self.g.shared).overrides = self.good_overrides.clone();
            self.error(ctx, format!("settings: {e}"));
         }
      }
   }

   fn apply(&mut self, ctx: &mut Context, s: Settings, look: Look, overrides: Table) {
      let audio_changed = s.audio != self.settings.audio;
      let player_changed = s.mpris.player != self.settings.mpris.player;
      lock(&self.g.shared).effective = s.to_table();
      self.settings = s;
      self.look = look;
      self.good_overrides = overrides;
      self.color_cache.clear();
      if audio_changed {
         self.open_audio();
      }
      if player_changed {
         self.g.media.send(Command::Select(self.settings.mpris.player.clone()));
      }
      self.update_fps(ctx);
   }

   fn update_fps(&mut self, ctx: &mut Context) {
      let g = &self.settings.general;
      let idle = g.idle_after > 0.0 && self.silent_for >= g.idle_after;
      let fps = if idle { g.idle_fps } else { g.fps }.clamp(1, 1000);
      if fps != self.fps {
         self.fps = fps;
         ctx.runtime_mut().set_fps(fps);
         ctx.runtime_mut().set_tps(fps);
      }
   }

   fn action(&mut self, ctx: &mut Context, name: &str) {
      let s = self.settings.clone();
      let step = |list: &[&str], cur: &str, fwd: bool| -> String {
         let i = list.iter().position(|x| *x == cur).unwrap_or(0);
         let n = list.len();
         list[if fwd { (i + 1) % n } else { (i + n - 1) % n }].to_string()
      };
      match name {
         "quit" => ctx.exit(),
         "reload" => ctx.reload(),
         "toggle_debug" => ctx.toggle_debug(),
         "help" => self.notify(keys::help(), 8.0),
         "next_shape" | "prev_shape" => {
            let names: Vec<&str> = Shape::ALL.iter().map(|s| s.name()).collect();
            let next = step(&names, s.style.shape.name(), name == "next_shape");
            self.notify(format!("shape: {next}"), 1.5);
            self.set("style.shape", Some(Value::String(next)));
         }
         "next_theme" | "prev_theme" => {
            let t = themes::step(&s.style.theme, name == "next_theme");
            self.set("style.theme", Some(Value::String(t.name.into())));
            self.set("style.colors", Some(Value::Array(Vec::new())));
            self.set("style.background", Some(Value::String(String::new())));
            self.notify(format!("theme: {}", t.name), 1.5);
         }
         "next_direction" | "prev_direction" => {
            let all = Direction::ALL;
            let i = all.iter().position(|d| *d == s.layout.direction).unwrap_or(0);
            let n = all.len();
            let next = all[if name == "next_direction" { (i + 1) % n } else { (i + n - 1) % n }];
            self.set_enum("layout.direction", next);
            let label = Value::try_from(next).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            self.notify(format!("direction: {label}"), 1.5);
         }
         "cycle_stereo" => {
            let next = match s.layout.stereo {
               StereoLayout::Mirror => StereoLayout::Split,
               StereoLayout::Split => StereoLayout::Outside,
               StereoLayout::Outside => StereoLayout::Mirror,
            };
            self.set_enum("layout.stereo", next);
            self.notify(format!("stereo: {next:?}").to_lowercase(), 1.5);
         }
         "cycle_channels" => {
            let next = match s.analysis.channels {
               ChannelMode::Stereo => ChannelMode::Mono,
               ChannelMode::Mono => ChannelMode::Left,
               ChannelMode::Left => ChannelMode::Right,
               ChannelMode::Right => ChannelMode::Stereo,
            };
            self.set_enum("analysis.channels", next);
            self.notify(format!("channels: {next:?}").to_lowercase(), 1.5);
         }
         "sensitivity_up" | "sensitivity_down" => {
            let f = if name == "sensitivity_up" { 1.1 } else { 1.0 / 1.1 };
            let v = (s.analysis.sensitivity * f).clamp(0.01, 100.0);
            self.set("analysis.sensitivity", Some(Value::Float(v)));
            self.notify(format!("sensitivity: {v:.2}"), 1.0);
         }
         "toggle_autosens" => self.toggle(&s, "analysis.autosens", s.analysis.autosens, "autosens"),
         "toggle_peaks" => self.toggle(&s, "style.peaks.enabled", s.style.peaks.enabled, "peaks"),
         "toggle_overlay" => self.toggle(&s, "overlay.enabled", s.overlay.enabled, "overlay"),
         "toggle_fps" => self.toggle(&s, "overlay.fps.enabled", s.overlay.fps.enabled, "fps"),
         "toggle_waves" => self.toggle(&s, "analysis.waves", s.analysis.waves, "waves"),
         "cycle_monstercat" => {
            let next = if s.analysis.monstercat >= 3.0 { 0.0 } else { s.analysis.monstercat.floor() + 1.0 };
            self.set("analysis.monstercat", Some(Value::Float(next)));
            self.notify(format!("monstercat: {next}"), 1.0);
         }
         "wider" | "narrower" => {
            let w = s.layout.bar_width as i64 + if name == "wider" { 1 } else { -1 };
            self.set("layout.bar_width", Some(Value::Integer(w.clamp(1, 64))));
            self.set("analysis.bars", Some(Value::Integer(0)));
         }
         "more_spacing" | "less_spacing" => {
            let sp = s.layout.spacing as i64 + if name == "more_spacing" { 1 } else { -1 };
            self.set("layout.spacing", Some(Value::Integer(sp.clamp(0, 64))));
         }
         "play_pause" => self.g.media.send(Command::PlayPause),
         "next_track" => self.g.media.send(Command::Next),
         "previous_track" => self.g.media.send(Command::Previous),
         "seek_forward" => self.g.media.send(Command::Seek(5.0)),
         "seek_backward" => self.g.media.send(Command::Seek(-5.0)),
         other => self.error(ctx, format!("unknown action `{other}` (see `kava --list actions`)")),
      }
   }

   fn toggle(&mut self, _s: &Settings, path: &str, cur: bool, label: &str) {
      self.set(path, Some(Value::Boolean(!cur)));
      self.notify(format!("{label}: {}", if cur { "off" } else { "on" }), 1.0);
   }

   fn key(&mut self, ctx: &mut Context, key: &str) {
      // on_key, then a `keys` entry, then the defaults
      let mut handled = false;
      let mut binding: Option<String> = None;
      let mut result: Option<Result<(), String>> = None;
      if let Some(cfg) = ctx.config() {
         if let Some(f) = lua_api::hook(cfg, "on_key") {
            match f.call::<Option<bool>>(key) {
               Ok(h) => handled = h.unwrap_or(false),
               Err(e) => result = Some(Err(format!("on_key: {e}"))),
            }
         }
         if !handled && let Some(f) = lua_api::key_function(cfg, key) {
            handled = true;
            result = Some(f.call::<()>(()).map_err(|e| format!("keys[{key}]: {e}")));
         }
      }
      if let Some(Err(e)) = result {
         self.error(ctx, e);
      }
      if handled {
         return;
      }
      match self.settings.keys.get(key) {
         Some(crate::settings::KeyBinding::Action(a)) => binding = Some(a.clone()),
         Some(crate::settings::KeyBinding::Off(false)) => return,
         _ => {}
      }
      if let Some(a) = binding.or_else(|| keys::default_action(key).map(str::to_string)) {
         self.action(ctx, &a);
      }
      // apply now, so the next key in the same frame sees the new value
      if lock(&self.g.shared).dirty {
         self.rebuild(ctx);
      }
   }

   fn parse_color_cached(&mut self, c: &str) -> Option<RGB> {
      if let Some(v) = self.color_cache.get(c) {
         return *v;
      }
      let v = parse_color(c);
      if self.color_cache.len() > 4096 {
         self.color_cache.clear();
      }
      self.color_cache.insert(c.to_string(), v);
      v
   }

   fn color_value(&mut self, v: &LuaValue) -> Option<RGB> {
      match v {
         LuaValue::String(s) => {
            let s = s.to_string_lossy();
            self.parse_color_cached(&s)
         }
         LuaValue::Table(t) => {
            let get = |k: &str, i: usize| t.get::<Option<f32>>(k).ok().flatten().or(t.get::<Option<f32>>(i).ok().flatten());
            Some(RGB::new(get("r", 1)?, get("g", 2)?, get("b", 3)?))
         }
         _ => None,
      }
   }

   /// Run the per-frame Lua hooks. Errors are collected, not fatal.
   fn run_hooks(&mut self, ctx: &mut Context, errors: &mut Vec<String>) -> Vec<OverlayItem> {
      let Some(cfg) = ctx.config() else { return Vec::new() };
      let (Some(lua), on_frame, bars, bar_color, overlay, on_track) = (
         cfg.lua(),
         lua_api::hook(cfg, "on_frame"),
         lua_api::hook(cfg, "bars"),
         lua_api::hook(cfg, "bar_color"),
         lua_api::hook(cfg, "widgets"),
         lua_api::hook(cfg, "on_track"),
      ) else {
         return Vec::new();
      };

      let key = self.track.as_ref().map(Track::key);
      if key != self.track_key {
         self.track_key = key;
         if let Some(f) = &on_track {
            let r = lua_api::track_arg(lua, self.track.as_ref()).and_then(|t| f.call::<()>(t));
            if let Err(e) = r {
               errors.push(format!("on_track: {e}"));
            }
         }
      }

      let mut items = Vec::new();
      if on_frame.is_some() || bars.is_some() || overlay.is_some() {
         let live = lock(&self.g.shared).live.clone();
         let state = match lua_api::state_table(lua, &live, self.track.as_ref()) {
            Ok(s) => s,
            Err(e) => {
               errors.push(format!("state: {e}"));
               return items;
            }
         };
         if let Some(f) = &on_frame
            && let Err(e) = f.call::<()>(&state)
         {
            errors.push(format!("on_frame: {e}"));
         }
         if let Some(f) = &bars {
            let input = lua.create_sequence_from(self.pipe.values.iter().copied());
            match input.and_then(|v| f.call::<Option<Vec<f32>>>((v, &state))) {
               Ok(Some(v)) => {
                  self.pipe.values = v;
                  if self.settings.style.shape != Shape::Scope {
                     self.pipe.resample(self.geo.bars);
                  }
               }
               Ok(None) => {}
               Err(e) => errors.push(format!("bars: {e}")),
            }
         }
         if let Some(f) = &overlay {
            match f.call::<LuaValue>(&state) {
               Ok(v) => items = self.overlay_items(v),
               Err(e) => errors.push(format!("widgets: {e}")),
            }
         }
      }

      self.bar_colors.clear();
      if let Some(f) = &bar_color {
         let bar = match lua.create_table() {
            Ok(t) => t,
            Err(e) => {
               errors.push(format!("bar_color: {e}"));
               return items;
            }
         };
         let n = self.pipe.values.len();
         let _ = bar.set("count", n);
         let _ = bar.set("time", self.time);
         let _ = bar.set("beat", self.pipe.stats.beat);
         for i in 0..n {
            let r: mlua::Result<LuaValue> = (|| {
               bar.set("index", i + 1)?;
               bar.set("value", self.pipe.values[i])?;
               bar.set("peak", self.pipe.peaks.get(i).copied().unwrap_or(0.0))?;
               bar.set("freq", self.pipe.freqs.get(i).copied().unwrap_or(0.0))?;
               bar.set("channel", self.pipe.channels.get(i).map_or("mono", |c| c.name()))?;
               f.call(&bar)
            })();
            match r {
               Ok(v) => {
                  let c = self.color_value(&v);
                  self.bar_colors.push(c);
               }
               Err(e) => {
                  errors.push(format!("bar_color: {e}"));
                  self.bar_colors.clear();
                  break;
               }
            }
         }
      }
      items
   }

   fn overlay_items(&mut self, v: LuaValue) -> Vec<OverlayItem> {
      let list: Vec<LuaValue> = match v {
         LuaValue::Table(t) if t.raw_len() > 0 || t.get::<LuaValue>("text").map(|v| v.is_nil()).unwrap_or(true) => {
            if t.raw_len() == 0 {
               return Vec::new();
            }
            t.sequence_values::<LuaValue>().filter_map(Result::ok).collect()
         }
         LuaValue::Table(t) => vec![LuaValue::Table(t)],
         LuaValue::String(s) => vec![LuaValue::String(s)],
         _ => return Vec::new(),
      };
      list.into_iter().filter_map(|v| self.overlay_item(v)).collect()
   }

   fn overlay_item(&mut self, v: LuaValue) -> Option<OverlayItem> {
      match v {
         LuaValue::String(s) => Some(OverlayItem { text: s.to_string_lossy(), ..Default::default() }),
         LuaValue::Table(t) => {
            let text: String = t.get::<Option<String>>("text").ok().flatten().or_else(|| t.get::<Option<String>>(1).ok().flatten())?;
            let anchor = t
               .get::<Option<String>>("position")
               .ok()
               .flatten()
               .and_then(|p| Value::String(p).try_into::<Anchor>().ok())
               .unwrap_or_default();
            let color = |this: &mut Self, k: &str| t.get::<LuaValue>(k).ok().and_then(|v| this.color_value(&v));
            let flag = |k: &str| t.get::<Option<bool>>(k).ok().flatten().unwrap_or(false);
            Some(OverlayItem {
               text,
               anchor,
               x: t.get::<Option<i32>>("x").ok().flatten().unwrap_or(0),
               y: t.get::<Option<i32>>("y").ok().flatten().unwrap_or(0),
               fg: color(self, "fg"),
               bg: color(self, "bg"),
               bold: flag("bold"),
               italic: flag("italic"),
               dim: flag("dim"),
            })
         }
         _ => None,
      }
   }

   fn widget(w: &Widget, look: &WidgetLook, text: String) -> OverlayItem {
      OverlayItem {
         text,
         anchor: w.position,
         x: w.x,
         y: w.y,
         fg: look.fg,
         bg: look.bg,
         bold: w.bold,
         ..Default::default()
      }
   }

   fn builtin_overlay(&mut self, ctx: &Context) -> Vec<OverlayItem> {
      let mut items = Vec::new();
      let o = &self.settings.overlay;
      if let Some(err) = &self.audio_error {
         items.push(OverlayItem {
            text: format!("no audio: {err}\nretrying… (kava --list backends)"),
            anchor: Anchor::Center,
            dim: true,
            ..Default::default()
         });
      }
      if !o.enabled {
         return items;
      }
      if o.now_playing.enabled
         && self.settings.mpris.enabled
         && let Some(t) = &self.track
         && !t.title.is_empty()
      {
         let text = fill_template(&o.now_playing.format, |k| track_field(t, k));
         items.push(Self::widget(&o.now_playing, &self.look.now_playing, text));
      }
      if o.fps.enabled {
         let fps = format!("{:.0}", ctx.runtime().fps());
         let text = fill_template(&o.fps.format, |k| (k == "fps").then(|| fps.clone()));
         items.push(Self::widget(&o.fps, &self.look.fps, text));
      }
      let now = Instant::now();
      self.notices.retain(|(_, until)| *until > now);
      if o.notifications.enabled {
         for (text, _) in &self.notices {
            let lines: Vec<String> = text.lines().map(|l| format!(" {l} ")).collect();
            items.push(Self::widget(&o.notifications, &self.look.notifications, lines.join("\n")));
         }
      }
      items
   }
}

/// First line of an error, without the script path, capped in length.
fn short(msg: &str) -> String {
   let line = msg.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
   // "...dir/config.lua:12: boom" -> "config.lua:12: boom"
   let line = line
      .split(' ')
      .map(|w| if w.contains(".lua:") { w.rsplit('/').next().unwrap_or(w) } else { w })
      .collect::<Vec<_>>()
      .join(" ");
   let mut out: String = line.chars().take(100).collect();
   if line.chars().count() > 100 {
      out.push('…');
   }
   out
}

/// `{key}` / `{key:fallback}` substitution (like `konfig.fmt`).
pub fn fill_template(template: &str, get: impl Fn(&str) -> Option<String>) -> String {
   let mut out = String::with_capacity(template.len());
   let mut rest = template;
   while let Some(open) = rest.find('{') {
      out.push_str(&rest[..open]);
      let after = &rest[open + 1..];
      let Some(close) = after.find('}') else {
         out.push_str(&rest[open..]);
         return out;
      };
      let inner = &after[..close];
      let (key, fallback) = inner.split_once(':').unwrap_or((inner, ""));
      match get(key.trim()).filter(|v| !v.is_empty()) {
         Some(v) => out.push_str(&v),
         None => out.push_str(fallback),
      }
      rest = &after[close + 1..];
   }
   out.push_str(rest);
   out
}

fn track_field(t: &Track, key: &str) -> Option<String> {
   Some(match key {
      "title" => t.title.clone(),
      "artist" => t.artist(),
      "album" => t.album.clone(),
      "status" => t.status.clone(),
      "status_icon" => t.status_icon().into(),
      "player" => t.player.clone(),
      "position" => lua_api::fmt_time(t.position()),
      "length" => lua_api::fmt_time(t.length),
      "percent" => format!("{:.0}", t.progress() * 100.0),
      "volume" => format!("{:.0}", t.volume * 100.0),
      _ => return None,
   })
}

impl App for KavaApp {
   const NAME: &'static str = "kava";

   fn settings() -> LoopSettings {
      let debug = GLOBALS.get().is_some_and(|g| g.debug);
      LoopSettings::default().fps(60).tps(60).auto_reload(true).debug(debug)
   }

   fn config() -> Option<KonfigBuilder> {
      GLOBALS.get().map(builder)
   }

   fn init(ctx: &mut Context) -> AppResult<Self> {
      let g = GLOBALS.get().ok_or("kava globals not initialized")?;
      let overrides = lock(&g.shared).overrides.clone();
      let (settings, look) = settings_for(ctx.config(), &g.cli, &overrides).map_err(|e| format!("config: {e}"))?;
      let now = Instant::now();
      let mut app = Self {
         g,
         look,
         good_overrides: overrides,
         kava: None,
         audio_error: None,
         retry_at: now,
         geo: Geometry::default(),
         pipe: Pipeline::default(),
         bar_colors: Vec::new(),
         color_cache: HashMap::new(),
         wave: Vec::new(),
         scope_norm: 0.1,
         overlay: Vec::new(),
         notices: Vec::new(),
         start: now,
         last: now,
         time: 0.0,
         dt: 0.0,
         silent_for: 0.0,
         fps: 0,
         track_key: None,
         track: None,
         errors: HashMap::new(),
         settings: Settings::default(),
      };
      lock(&g.shared).effective = settings.to_table();
      if settings.general.debug {
         ctx.runtime_mut().set_debug(true);
      }
      g.media.send(Command::Select(settings.mpris.player.clone()));
      app.settings = settings;
      app.geo = Geometry::new(&app.settings, ctx.area(), Pipeline::wants_stereo(&app.settings), 4096);
      app.open_audio();
      app.update_fps(ctx);
      Ok(app)
   }

   fn event(&mut self, ctx: &mut Context, event: Event) {
      if let Event::Key(k) = event
         && k.kind != KeyEventKind::Release
         && let Some(name) = keys::name(&k)
      {
         self.key(ctx, &name);
      }
   }

   fn reloaded(&mut self, ctx: &mut Context) {
      lock(&self.g.shared).overrides.clear();
      self.good_overrides.clear();
      self.track_key = None;
      self.rebuild(ctx);
      self.notify("config reloaded", 1.5);
   }

   fn reload_failed(&mut self, ctx: &mut Context, error: &str) {
      self.notify(format!("⚠ config not reloaded: {}", short(error)), 6.0);
      let _ = ctx;
   }

   fn tick(&mut self, ctx: &mut Context) {
      let now = Instant::now();
      self.dt = now.duration_since(self.last).as_secs_f64().min(0.25);
      self.last = now;
      self.time = now.duration_since(self.start).as_secs_f64();

      if let Some(cfg) = ctx.config() {
         for line in cfg.take_log() {
            ctx.info(line);
         }
      }
      self.ensure_audio();

      // geometry and analyzer size
      let stereo = self.stereo();
      let max = self.kava.as_ref().map_or(4096, |k| k.config().max_bars());
      self.geo = Geometry::new(&self.settings, ctx.area(), stereo, max);
      let per = self.geo.per_channel(stereo);
      if let Some(k) = &mut self.kava {
         let want = self.settings.analyzer(per);
         let have = k.config();
         let differs = want.bars != have.bars
            || want.low_cutoff != have.low_cutoff
            || want.high_cutoff.min(k.source().sample_rate / 2) != have.high_cutoff
            || want.bass_cutoff != have.bass_cutoff
            || want.autosens != have.autosens
            || want.noise_reduction != have.noise_reduction
            || want.gravity != have.gravity
            || want.integral != have.integral;
         if differs && let Err(e) = k.set_config(want) {
            let msg = format!("analysis: {e}");
            self.error(ctx, msg);
         }
      }

      // analyze
      match &mut self.kava {
         Some(k) => {
            k.frame(self.fps.max(1) as f64);
            self.pipe.arrange(k.last_frame(), k.analyzer().band_edges(), &self.settings, &self.geo);
            let n = if self.settings.style.shape == Shape::Scope { 2048 } else { 0 };
            self.wave.resize(n, 0.0);
            k.waveform(&mut self.wave);
         }
         None => {
            let silent = kava::Frame {
               bars: vec![0.0; per * if stereo { 2 } else { 1 }],
               channels: if stereo { kava::ChannelCount::Stereo } else { kava::ChannelCount::Mono },
               silent: true,
               sensitivity: 1.0,
            };
            self.pipe.arrange(&silent, &[], &self.settings, &self.geo);
            self.wave.fill(0.0);
         }
      }
      if self.settings.style.shape != Shape::Scope {
         self.pipe.resample(self.geo.bars);
      } else if self.settings.style.scope.normalize {
         let peak = self.wave.iter().fold(0.0f32, |m, s| m.max(s.abs()));
         self.scope_norm = (self.scope_norm * (1.0 - self.dt as f32)).max(peak).max(0.02);
         let k = 0.9 / self.scope_norm;
         self.wave.iter_mut().for_each(|s| *s *= k);
      }
      self.pipe.measure(self.dt);
      self.silent_for = if self.pipe.stats.silent { self.silent_for + self.dt } else { 0.0 };
      self.update_fps(ctx);

      self.track = if self.settings.mpris.enabled { self.g.media.track() } else { None };
      {
         let mut b = lock(&self.g.shared);
         b.live = Live {
            width: ctx.area().width,
            height: ctx.area().height,
            fps: ctx.runtime().fps(),
            time: self.time,
            dt: self.dt,
            bars: self.pipe.values.clone(),
            peaks: self.pipe.peaks.clone(),
            freqs: self.pipe.freqs.clone(),
            stats: self.pipe.stats.clone(),
            source: std::mem::take(&mut b.live.source),
            sensitivity: self.kava.as_ref().map_or(1.0, |k| k.analyzer().sensitivity()),
         };
      }

      let mut errors = Vec::new();
      let lua_items = self.run_hooks(ctx, &mut errors);
      self.pipe.finish(&self.settings, self.dt);
      if self.bar_colors.len() != self.pipe.values.len() {
         self.bar_colors.clear();
      }
      for e in errors {
         self.error(ctx, e);
      }

      let mut overlay = self.builtin_overlay(ctx);
      if self.settings.overlay.enabled {
         overlay.extend(lua_items);
      }
      self.overlay = overlay;

      // requests from Lua
      let (requests, dirty) = {
         let mut b = lock(&self.g.shared);
         (std::mem::take(&mut b.requests), b.dirty)
      };
      for r in requests {
         match r {
            Request::Quit => ctx.exit(),
            Request::Reload => ctx.reload(),
            Request::ToggleDebug => ctx.toggle_debug(),
            Request::Notify(text, secs) => self.notify(text, secs),
            Request::Action(a) => self.action(ctx, &a),
         }
      }
      if dirty || lock(&self.g.shared).dirty {
         self.rebuild(ctx);
      }
   }

   fn render(&self, _ctx: &Context, frame: &mut Frame) {
      let screen = frame.area();
      let scene = Scene {
         settings: &self.settings,
         look: &self.look,
         geo: &self.geo,
         values: &self.pipe.values,
         peaks: &self.pipe.peaks,
         bar_colors: &self.bar_colors,
         wave: &self.wave,
         time: self.time,
      };
      let buf = frame.buffer_mut();
      render::draw(buf, screen, &scene);
      render::overlay::draw(buf, screen, &self.overlay);
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn templates() {
      let get = |k: &str| match k {
         "a" => Some("1".to_string()),
         "e" => Some(String::new()),
         _ => None,
      };
      assert_eq!(fill_template("x{a}y{b:none}{e:empty}{", get), "x1ynoneempty{");
      assert_eq!(short("bar_color: runtime error: /a/b/...c/config.lua:3: boom\nstack traceback:"), "bar_color: runtime error: config.lua:3: boom");
   }
}
