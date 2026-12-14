//! The `kava` and `mpris` Lua globals, and calling the config's hooks.
//!
//! Both globals are read-only proxies (`konfig::lua::readonly`) over tables built here plus
//! the embedded `lua/*.lua` helper files, so a config can use but not break them.

use std::sync::{Arc, Mutex, MutexGuard};

use katatui::konfig::lua::{from_toml, readonly, to_toml};
use katatui::konfig::mlua::{self, Function, Lua, Table, Value as LuaValue};
use katatui::konfig::{Konfig, Table as Config, Value};

use crate::media::{Command, Media, Track};
use crate::pipeline::Stats;
use crate::themes;

const KAVA_LUA: &str = include_str!("../lua/kava.lua");
const MPRIS_LUA: &str = include_str!("../lua/mpris.lua");

/// Requests from Lua to the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
   Quit,
   Reload,
   ToggleDebug,
   Notify(String, f64),
   Action(String),
}

/// What Lua can read about the running visualizer.
#[derive(Clone, Debug, Default)]
pub struct Live {
   pub width: u16,
   pub height: u16,
   pub fps: f32,
   pub time: f64,
   pub dt: f64,
   pub bars: Vec<f32>,
   pub peaks: Vec<f32>,
   pub freqs: Vec<f32>,
   pub stats: Stats,
   pub source: String,
   pub sensitivity: f64,
}

/// State shared between the app and the Lua API.
#[derive(Default)]
pub struct Bridge {
   /// Live overrides from `kava.set`, merged over the config's values.
   pub overrides: Config,
   pub dirty: bool,
   /// The settings in effect, as a table (for `kava.get`).
   pub effective: Config,
   pub requests: Vec<Request>,
   pub live: Live,
}

pub type Shared = Arc<Mutex<Bridge>>;

pub fn lock(shared: &Shared) -> MutexGuard<'_, Bridge> {
   shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn split(path: &str) -> Vec<&str> {
   path.split('.').map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// Set (or with `None`, remove) `path` in `table`.
pub fn set_path(table: &mut Config, path: &str, value: Option<Value>) {
   let parts = split(path);
   let Some((last, parents)) = parts.split_last() else {
      if let Some(Value::Table(t)) = value {
         crate::settings::merge(table, &t);
      }
      return;
   };
   let mut t = table;
   for p in parents {
      let entry = t.entry(p.to_string()).or_insert_with(|| Value::Table(Config::new()));
      if !entry.is_table() {
         *entry = Value::Table(Config::new());
      }
      let Value::Table(next) = entry else { unreachable!() };
      t = next;
   }
   match value {
      Some(v) => {
         t.insert(last.to_string(), v);
      }
      None => {
         t.remove(*last);
      }
   }
}

pub fn get_path<'a>(table: &'a Config, path: &str) -> Option<&'a Value> {
   let mut parts = split(path).into_iter();
   let first = parts.next()?;
   let mut v = table.get(first)?;
   for p in parts {
      v = v.as_table()?.get(p)?;
   }
   Some(v)
}

fn track_table(lua: &Lua, t: &Track) -> mlua::Result<Table> {
   let tt = lua.create_table()?;
   tt.set("title", t.title.as_str())?;
   tt.set("artist", t.artist())?;
   tt.set("artists", lua.create_sequence_from(t.artists.iter().map(String::as_str))?)?;
   tt.set("album", t.album.as_str())?;
   tt.set("status", t.status.as_str())?;
   tt.set("status_icon", t.status_icon())?;
   tt.set("playing", t.playing())?;
   tt.set("player", t.player.as_str())?;
   tt.set("bus_name", t.bus_name.as_str())?;
   tt.set("position", fmt_time(t.position()))?;
   tt.set("length", fmt_time(t.length))?;
   tt.set("position_seconds", t.position())?;
   tt.set("length_seconds", t.length)?;
   tt.set("progress", t.progress())?;
   tt.set("percent", (t.progress() * 100.0).round() as i64)?;
   tt.set("volume", t.volume)?;
   tt.set("art_url", t.art_url.as_str())?;
   tt.set("url", t.url.as_str())?;
   tt.set("track_id", t.track_id.as_str())?;
   tt.set("shuffle", t.shuffle)?;
   tt.set("loop_status", t.loop_status.as_str())?;
   Ok(tt)
}

/// Seconds as m:ss / h:mm:ss.
pub fn fmt_time(secs: f64) -> String {
   let s = secs.max(0.0) as u64;
   let (h, m, s) = (s / 3600, s % 3600 / 60, s % 60);
   if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Register `kava` and `mpris`. Runs before every config load (konfig's `lua_setup`).
pub fn install(lua: &Lua, shared: &Shared, media: &Media) -> mlua::Result<()> {
   let kava = kava_raw(lua, shared)?;
   let kava: Table = lua.load(KAVA_LUA).set_name("@kava.lua").call(kava)?;
   lua.globals().set("kava", readonly(lua, kava, "kava")?)?;

   let mpris = mpris_raw(lua, media)?;
   let mpris: Table = lua.load(MPRIS_LUA).set_name("@mpris.lua").call(mpris)?;
   lua.globals().set("mpris", readonly(lua, mpris, "mpris")?)?;
   Ok(())
}

fn request(shared: &Shared, r: Request) {
   lock(shared).requests.push(r);
}

fn kava_raw(lua: &Lua, shared: &Shared) -> mlua::Result<Table> {
   let t = lua.create_table()?;
   macro_rules! func {
      ($name:literal, |$sh:ident, $lua:ident, $args:tt : $ty:ty| $body:expr) => {{
         let $sh = shared.clone();
         t.set(
            $name,
            lua.create_function(move |$lua, $args: $ty| {
               #[allow(unused_variables)]
               let $sh = &$sh;
               $body
            })?,
         )?;
      }};
   }
   func!("set", |shared, _lua, (path, value): (String, LuaValue)| {
      let value = to_toml(value)?;
      let mut b = lock(shared);
      set_path(&mut b.overrides, &path, value);
      b.dirty = true;
      Ok(())
   });
   func!("apply", |shared, _lua, value: Table| {
      let Some(Value::Table(v)) = to_toml(LuaValue::Table(value))? else { return Ok(()) };
      let mut b = lock(shared);
      crate::settings::merge(&mut b.overrides, &v);
      b.dirty = true;
      Ok(())
   });
   func!("reset", |shared, _lua, path: Option<String>| {
      let mut b = lock(shared);
      match path {
         Some(p) => set_path(&mut b.overrides, &p, None),
         None => b.overrides.clear(),
      }
      b.dirty = true;
      Ok(())
   });
   func!("get", |shared, lua, path: Option<String>| {
      let b = lock(shared);
      match path {
         None => from_toml(lua, &Value::Table(b.effective.clone())),
         Some(p) => match get_path(&b.effective, &p) {
            Some(v) => from_toml(lua, v),
            None => Ok(LuaValue::Nil),
         },
      }
   });
   func!("quit", |shared, _lua, (): ()| {
      request(shared, Request::Quit);
      Ok(())
   });
   func!("reload", |shared, _lua, (): ()| {
      request(shared, Request::Reload);
      Ok(())
   });
   func!("toggle_debug", |shared, _lua, (): ()| {
      request(shared, Request::ToggleDebug);
      Ok(())
   });
   func!("notify", |shared, _lua, (text, secs): (String, Option<f64>)| {
      request(shared, Request::Notify(text, secs.unwrap_or(3.0)));
      Ok(())
   });
   func!("action", |shared, _lua, name: String| {
      request(shared, Request::Action(name));
      Ok(())
   });
   func!("size", |shared, _lua, (): ()| {
      let b = lock(shared);
      Ok((b.live.width, b.live.height))
   });
   func!("time", |shared, _lua, (): ()| Ok(lock(shared).live.time));
   func!("dt", |shared, _lua, (): ()| Ok(lock(shared).live.dt));
   func!("fps", |shared, _lua, (): ()| Ok(lock(shared).live.fps));
   func!("energy", |shared, _lua, (): ()| Ok(lock(shared).live.stats.energy));
   func!("bass", |shared, _lua, (): ()| Ok(lock(shared).live.stats.bass));
   func!("mid", |shared, _lua, (): ()| Ok(lock(shared).live.stats.mid));
   func!("treble", |shared, _lua, (): ()| Ok(lock(shared).live.stats.treble));
   func!("beat", |shared, _lua, (): ()| Ok(lock(shared).live.stats.beat));
   func!("silent", |shared, _lua, (): ()| Ok(lock(shared).live.stats.silent));
   func!("sensitivity", |shared, _lua, (): ()| Ok(lock(shared).live.sensitivity));
   func!("source", |shared, _lua, (): ()| Ok(lock(shared).live.source.clone()));
   func!("bars", |shared, lua, (): ()| lua.create_sequence_from(lock(shared).live.bars.clone()));
   func!("peaks", |shared, lua, (): ()| lua.create_sequence_from(lock(shared).live.peaks.clone()));
   func!("frequencies", |shared, lua, (): ()| lua.create_sequence_from(lock(shared).live.freqs.clone()));
   t.set("version", lua.create_function(|_, ()| Ok(env!("CARGO_PKG_VERSION")))?)?;
   t.set(
      "themes",
      lua.create_function(|lua, ()| {
         let all = lua.create_table()?;
         for th in themes::THEMES {
            let e = lua.create_table()?;
            e.set("colors", lua.create_sequence_from(th.colors.iter().copied())?)?;
            if let Some(bg) = th.background {
               e.set("background", bg)?;
            }
            all.set(th.name, e)?;
         }
         Ok(all)
      })?,
   )?;
   t.set("theme_names", lua.create_function(|lua, ()| lua.create_sequence_from(themes::names()))?)?;
   Ok(t)
}

fn mpris_raw(lua: &Lua, media: &Media) -> mlua::Result<Table> {
   let t = lua.create_table()?;
   macro_rules! getter {
      ($name:literal, |$track:ident| $body:expr, $default:expr) => {{
         let media = media.clone();
         t.set(
            $name,
            lua.create_function(move |_, (): ()| Ok(media.track().map(|$track| $body).unwrap_or($default)))?,
         )?;
      }};
   }
   macro_rules! command {
      ($name:literal, $ty:ty, |$arg:pat_param| $cmd:expr) => {{
         let media = media.clone();
         t.set(
            $name,
            lua.create_function(move |_, $arg: $ty| {
               media.send($cmd);
               Ok(())
            })?,
         )?;
      }};
   }
   getter!("available", |_t| true, false);
   getter!("player", |t| t.player.clone(), String::new());
   getter!("status", |t| t.status.clone(), "stopped".to_string());
   getter!("playing", |t| t.playing(), false);
   getter!("title", |t| t.title.clone(), String::new());
   getter!("artist", |t| t.artist(), String::new());
   getter!("album", |t| t.album.clone(), String::new());
   getter!("art_url", |t| t.art_url.clone(), String::new());
   getter!("position", |t| t.position(), 0.0);
   getter!("length", |t| t.length, 0.0);
   getter!("progress", |t| t.progress(), 0.0);
   getter!("volume", |t| t.volume, 0.0);
   getter!("shuffle", |t| t.shuffle, false);
   getter!("loop_status", |t| t.loop_status.clone(), "none".to_string());
   {
      let media = media.clone();
      t.set(
         "track",
         lua.create_function(move |lua, (): ()| match media.track() {
            Some(tr) => Ok(LuaValue::Table(track_table(lua, &tr)?)),
            None => Ok(LuaValue::Nil),
         })?,
      )?;
   }
   {
      let media = media.clone();
      t.set("error", lua.create_function(move |_, (): ()| Ok(media.error()))?)?;
   }
   {
      let media = media.clone();
      t.set("players", lua.create_function(move |lua, (): ()| lua.create_sequence_from(media.players()))?)?;
   }
   command!("play_pause", (), |()| Command::PlayPause);
   command!("play", (), |()| Command::Play);
   command!("pause", (), |()| Command::Pause);
   command!("stop", (), |()| Command::Stop);
   command!("next", (), |()| Command::Next);
   command!("previous", (), |()| Command::Previous);
   command!("seek", f64, |s| Command::Seek(s));
   command!("set_position", f64, |s| Command::SetPosition(s));
   command!("set_volume", f64, |v| Command::SetVolume(v));
   command!("set_shuffle", bool, |on| Command::SetShuffle(on));
   command!("set_loop", String, |s| Command::SetLoop(s));
   command!("select", Option<String>, |p| Command::Select(p.unwrap_or_default()));
   Ok(t)
}

/// A function the config defines (returned table first, then globals).
pub fn hook(cfg: &Konfig, name: &str) -> Option<Function> {
   let lookup = |t: Option<&Table>| t.and_then(|t| t.get::<Option<Function>>(name).ok().flatten());
   lookup(cfg.lua_root()).or_else(|| lookup(cfg.lua_env()))
}

/// The `keys` entry for `key` when it is a function.
pub fn key_function(cfg: &Konfig, key: &str) -> Option<Function> {
   let keys = |t: Option<&Table>| t.and_then(|t| t.get::<Option<Table>>("keys").ok().flatten());
   let keys = keys(cfg.lua_root()).or_else(|| keys(cfg.lua_env()))?;
   keys.get::<Option<Function>>(key).ok().flatten()
}

/// The `state` argument of the per-frame hooks.
pub fn state_table(lua: &Lua, live: &Live, track: Option<&Track>) -> mlua::Result<Table> {
   let s = lua.create_table()?;
   s.set("bars", lua.create_sequence_from(live.bars.iter().copied())?)?;
   s.set("peaks", lua.create_sequence_from(live.peaks.iter().copied())?)?;
   s.set("count", live.bars.len())?;
   s.set("energy", live.stats.energy)?;
   s.set("bass", live.stats.bass)?;
   s.set("mid", live.stats.mid)?;
   s.set("treble", live.stats.treble)?;
   s.set("beat", live.stats.beat)?;
   s.set("silent", live.stats.silent)?;
   s.set("time", live.time)?;
   s.set("dt", live.dt)?;
   s.set("width", live.width)?;
   s.set("height", live.height)?;
   s.set("fps", live.fps)?;
   s.set("sensitivity", live.sensitivity)?;
   if let Some(t) = track {
      s.set("track", track_table(lua, t)?)?;
   }
   Ok(s)
}

/// The argument of `on_track`.
pub fn track_arg(lua: &Lua, track: Option<&Track>) -> mlua::Result<LuaValue> {
   match track {
      Some(t) => Ok(LuaValue::Table(track_table(lua, t)?)),
      None => Ok(LuaValue::Nil),
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn paths() {
      let mut t = Config::new();
      set_path(&mut t, "style.colors", Some(Value::Array(vec![Value::String("red".into())])));
      set_path(&mut t, "style.shape", Some(Value::String("radial".into())));
      assert_eq!(get_path(&t, "style.shape").and_then(Value::as_str), Some("radial"));
      set_path(&mut t, "style.shape", None);
      assert!(get_path(&t, "style.shape").is_none());
      assert!(get_path(&t, "style.colors").is_some());
      set_path(&mut t, "general", Some(Value::Integer(3)));
      set_path(&mut t, "general.fps", Some(Value::Integer(30)));
      assert_eq!(get_path(&t, "general.fps").and_then(Value::as_integer), Some(30));
      assert_eq!(fmt_time(3725.0), "1:02:05");
      assert_eq!(fmt_time(65.0), "1:05");
   }
}
