//! MPRIS (media player D-Bus interface) on a background thread. The UI reads a snapshot and
//! sends commands; it never waits on D-Bus.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use mpris::{LoopStatus, PlaybackStatus, Player, PlayerFinder};

/// How often the player is polled when nothing happens.
const POLL: Duration = Duration::from_millis(400);
/// How often to look for players when there are none.
const RESCAN: Duration = Duration::from_secs(2);

/// What the current player reports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
   pub player: String,
   pub bus_name: String,
   /// "playing", "paused" or "stopped".
   pub status: String,
   pub title: String,
   pub artists: Vec<String>,
   pub album: String,
   pub art_url: String,
   pub url: String,
   pub track_id: String,
   /// Seconds; 0 if unknown.
   pub length: f64,
   pub volume: f64,
   pub shuffle: bool,
   /// "none", "track" or "playlist".
   pub loop_status: String,
   position: f64,
   position_at: Option<Instant>,
   rate: f64,
}

impl Track {
   pub fn artist(&self) -> String {
      self.artists.join(", ")
   }

   pub fn playing(&self) -> bool {
      self.status == "playing"
   }

   /// Position in seconds, extrapolated since the last poll while playing.
   pub fn position(&self) -> f64 {
      let mut p = self.position;
      if self.playing()
         && let Some(at) = self.position_at
      {
         p += at.elapsed().as_secs_f64() * self.rate;
      }
      if self.length > 0.0 { p.clamp(0.0, self.length) } else { p.max(0.0) }
   }

   /// `position / length`, 0 if the length is unknown.
   pub fn progress(&self) -> f64 {
      if self.length > 0.0 { (self.position() / self.length).clamp(0.0, 1.0) } else { 0.0 }
   }

   /// Identifies the song (changes fire `on_track`).
   pub fn key(&self) -> String {
      format!("{}\u{1f}{}\u{1f}{}\u{1f}{}", self.bus_name, self.track_id, self.title, self.artist())
   }

   pub fn status_icon(&self) -> &'static str {
      match self.status.as_str() {
         "playing" => "▶",
         "paused" => "⏸",
         _ => "■",
      }
   }
}

/// Commands for the player.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
   PlayPause,
   Play,
   Pause,
   Stop,
   Next,
   Previous,
   /// Relative, in seconds.
   Seek(f64),
   /// Absolute, in seconds.
   SetPosition(f64),
   SetVolume(f64),
   SetShuffle(bool),
   SetLoop(String),
   /// Prefer players matching this (case-insensitive substring); empty = most active.
   Select(String),
}

#[derive(Default)]
struct State {
   track: Option<Track>,
   players: Vec<String>,
   error: Option<String>,
}

/// Handle to the MPRIS thread.
#[derive(Clone)]
pub struct Media {
   state: Arc<Mutex<State>>,
   tx: Sender<Command>,
}

impl Media {
   /// Start the background thread.
   pub fn start(prefer: &str) -> Self {
      let state = Arc::new(Mutex::new(State::default()));
      let (tx, rx) = mpsc::channel();
      let shared = state.clone();
      let prefer = prefer.to_string();
      let spawned = thread::Builder::new().name("kava-mpris".into()).spawn(move || worker(shared, rx, prefer));
      if let Err(e) = spawned {
         state.lock().unwrap_or_else(|e| e.into_inner()).error = Some(format!("mpris thread: {e}"));
      }
      Self { state, tx }
   }

   fn lock(&self) -> MutexGuard<'_, State> {
      self.state.lock().unwrap_or_else(|e| e.into_inner())
   }

   /// The current track, if a player is around.
   pub fn track(&self) -> Option<Track> {
      self.lock().track.clone()
   }

   /// Names of every player on the bus.
   pub fn players(&self) -> Vec<String> {
      self.lock().players.clone()
   }

   /// The last D-Bus error, if the session bus is unreachable.
   pub fn error(&self) -> Option<String> {
      self.lock().error.clone()
   }

   pub fn send(&self, cmd: Command) {
      let _ = self.tx.send(cmd);
   }
}

fn status_name(s: PlaybackStatus) -> &'static str {
   match s {
      PlaybackStatus::Playing => "playing",
      PlaybackStatus::Paused => "paused",
      PlaybackStatus::Stopped => "stopped",
   }
}

fn loop_name(s: LoopStatus) -> &'static str {
   match s {
      LoopStatus::None => "none",
      LoopStatus::Track => "track",
      LoopStatus::Playlist => "playlist",
   }
}

fn pick(finder: &PlayerFinder, prefer: &str) -> (Option<Player>, Vec<String>) {
   let all = finder.find_all().unwrap_or_default();
   let names: Vec<String> = all.iter().map(|p| p.identity().to_string()).collect();
   if !prefer.is_empty() {
      let want = prefer.to_lowercase();
      if let Some(p) = all
         .into_iter()
         .find(|p| p.identity().to_lowercase().contains(&want) || p.bus_name().to_lowercase().contains(&want))
      {
         return (Some(p), names);
      }
   }
   (finder.find_active().ok(), names)
}

fn read(p: &Player) -> Track {
   let meta = p.get_metadata().ok();
   let status = p.get_playback_status().map(status_name).unwrap_or("stopped");
   let get = |f: &dyn Fn(&mpris::Metadata) -> Option<String>| meta.as_ref().and_then(f).unwrap_or_default();
   Track {
      player: p.identity().to_string(),
      bus_name: p.bus_name().to_string(),
      status: status.to_string(),
      title: get(&|m| m.title().map(str::to_string)),
      artists: meta.as_ref().and_then(|m| m.artists()).map(|a| a.into_iter().map(str::to_string).collect()).unwrap_or_default(),
      album: get(&|m| m.album_name().map(str::to_string)),
      art_url: get(&|m| m.art_url().map(str::to_string)),
      url: get(&|m| m.url().map(str::to_string)),
      track_id: get(&|m| m.track_id().map(|t| t.as_str().to_string())),
      length: meta.as_ref().and_then(|m| m.length()).map_or(0.0, |d| d.as_secs_f64()),
      volume: p.checked_get_volume().ok().flatten().unwrap_or(0.0),
      shuffle: p.checked_get_shuffle().ok().flatten().unwrap_or(false),
      loop_status: p.checked_get_loop_status().ok().flatten().map_or("none", loop_name).to_string(),
      position: p.checked_get_position().ok().flatten().map_or(0.0, |d| d.as_secs_f64()),
      position_at: Some(Instant::now()),
      rate: p.checked_get_playback_rate().ok().flatten().unwrap_or(1.0),
   }
}

fn apply(p: &Player, cmd: &Command, track: Option<&Track>) {
   let secs = |s: f64| Duration::from_secs_f64(s.max(0.0));
   let _ = match cmd {
      Command::PlayPause => p.play_pause(),
      Command::Play => p.play(),
      Command::Pause => p.pause(),
      Command::Stop => p.stop(),
      Command::Next => p.next(),
      Command::Previous => p.previous(),
      Command::Seek(s) => p.seek((s * 1e6) as i64),
      Command::SetPosition(s) => match p.get_metadata().ok().and_then(|m| m.track_id()) {
         Some(id) => p.set_position(id, &secs(*s)),
         None => {
            // no track id: seek relative to where we think we are
            let at = track.map_or(0.0, Track::position);
            p.seek(((s - at) * 1e6) as i64)
         }
      },
      Command::SetVolume(v) => p.set_volume(v.clamp(0.0, 1.0)),
      Command::SetShuffle(on) => p.set_shuffle(*on),
      Command::SetLoop(name) => match name.to_lowercase().as_str() {
         "track" => p.set_loop_status(LoopStatus::Track),
         "playlist" => p.set_loop_status(LoopStatus::Playlist),
         _ => p.set_loop_status(LoopStatus::None),
      },
      Command::Select(_) => Ok(()),
   };
}

fn worker(state: Arc<Mutex<State>>, rx: Receiver<Command>, mut prefer: String) {
   let lock = || state.lock().unwrap_or_else(|e| e.into_inner());
   let finder = loop {
      match PlayerFinder::new() {
         Ok(f) => break f,
         Err(e) => {
            lock().error = Some(format!("D-Bus: {e}"));
            match rx.recv_timeout(RESCAN * 5) {
               Err(RecvTimeoutError::Disconnected) => return,
               _ => continue,
            }
         }
      }
   };
   lock().error = None;

   let mut player: Option<Player> = None;
   let mut last_scan = Instant::now() - RESCAN;
   loop {
      let wait = if player.is_some() { POLL } else { RESCAN };
      match rx.recv_timeout(wait) {
         Ok(Command::Select(p)) => {
            prefer = p;
            player = None;
            last_scan = Instant::now() - RESCAN;
         }
         Ok(cmd) => {
            if let Some(p) = &player {
               let track = lock().track.clone();
               apply(p, &cmd, track.as_ref());
            }
         }
         Err(RecvTimeoutError::Timeout) => {}
         Err(RecvTimeoutError::Disconnected) => return,
      }

      // Re-pick now and then: the active player changes when another one starts playing.
      let stale = player.as_ref().is_none_or(|p| !p.is_running());
      if stale || last_scan.elapsed() >= RESCAN * 3 {
         let (p, names) = pick(&finder, &prefer);
         last_scan = Instant::now();
         let keep = match (&player, &p) {
            (Some(old), Some(new)) => old.unique_name() == new.unique_name(),
            _ => false,
         };
         if !keep {
            player = p;
         }
         lock().players = names;
      }
      let track = player.as_ref().map(read);
      lock().track = track;
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn position_extrapolates_and_clamps() {
      let mut t = Track {
         status: "playing".into(),
         length: 10.0,
         position: 9.99,
         position_at: Some(Instant::now() - Duration::from_secs(5)),
         rate: 1.0,
         ..Track::default()
      };
      assert_eq!(t.position(), 10.0);
      assert_eq!(t.progress(), 1.0);
      t.status = "paused".into();
      assert!((t.position() - 9.99).abs() < 1e-9);
      assert_eq!(Track::default().progress(), 0.0);
   }
}
