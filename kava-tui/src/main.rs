//! kava: a Lua-scriptable terminal audio visualizer.

mod app;
mod geometry;
mod keys;
mod lua_api;
mod media;
mod pipeline;
mod render;
mod settings;
mod themes;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use clap::{Parser, ValueEnum};
use katatui::konfig::{Table, Value};
use kava::Backend;

use crate::app::{GLOBALS, Globals};
use crate::lua_api::Bridge;

#[derive(Parser, Debug)]
#[command(name = "kava", version, about = "A modern, fully scriptable terminal audio visualizer")]
struct Cli {
   /// Config file (.lua or .toml). Default: ~/.config/kava/config.lua, created on first run.
   #[arg(short, long, value_name = "PATH")]
   config: Option<PathBuf>,
   /// Audio backend: auto, pulse, alsa, jack, fifo, synthetic.
   #[arg(short, long)]
   backend: Option<String>,
   /// Device, source or FIFO path for the backend.
   #[arg(short = 'D', long)]
   device: Option<String>,
   /// Visualize a built-in demo signal instead of real audio.
   #[arg(long)]
   demo: bool,
   /// Shape: bars, blocks, braille, dots, line, area, scope, radial, chars.
   #[arg(short, long)]
   shape: Option<String>,
   /// Color theme (see --list themes).
   #[arg(short, long)]
   theme: Option<String>,
   /// Start with the debug bar.
   #[arg(long)]
   debug: bool,
   /// Print the default config and exit.
   #[arg(long)]
   print_config: bool,
   /// Load and validate the config, then exit.
   #[arg(long)]
   check: bool,
   /// List something and exit.
   #[arg(long, value_enum, value_name = "WHAT")]
   list: Option<List>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum List {
   Backends,
   Themes,
   Shapes,
   Actions,
   Keys,
}

fn cli_overrides(cli: &Cli) -> Table {
   let mut t = Table::new();
   let mut set = |path: &str, v: String| lua_api::set_path(&mut t, path, Some(Value::String(v)));
   if cli.demo {
      set("audio.backend", "synthetic".into());
   }
   if let Some(b) = &cli.backend {
      set("audio.backend", b.clone());
   }
   if let Some(d) = &cli.device {
      set("audio.device", d.clone());
   }
   if let Some(s) = &cli.shape {
      set("style.shape", s.clone());
   }
   if let Some(th) = &cli.theme {
      set("style.theme", th.clone());
      lua_api::set_path(&mut t, "style.colors", Some(Value::Array(Vec::new())));
   }
   t
}

fn list(what: List) {
   match what {
      List::Backends => {
         for b in Backend::ALL {
            let note = if b.is_compiled() { "" } else { "  (not compiled in)" };
            println!("{:<10}{note}", b.name());
         }
         match kava::input::detect() {
            Some(b) => println!("\nauto picks: {b}"),
            None => println!("\nauto picks: nothing available right now"),
         }
      }
      List::Themes => {
         for t in themes::THEMES {
            println!("{:<12} {}", t.name, t.colors.join(" "));
         }
      }
      List::Shapes => settings::Shape::ALL.iter().for_each(|s| println!("{}", s.name())),
      List::Actions => keys::actions().iter().for_each(|a| println!("{a}")),
      List::Keys => println!("{}", keys::help()),
   }
}

fn main() -> ExitCode {
   let cli = Cli::parse();
   if cli.print_config {
      print!("{}", app::DEFAULT_CONFIG);
      return ExitCode::SUCCESS;
   }
   if let Some(what) = cli.list {
      list(what);
      return ExitCode::SUCCESS;
   }

   let globals = Globals {
      shared: Arc::new(Mutex::new(Bridge::default())),
      media: media::Media::start(""),
      cli: cli_overrides(&cli),
      config_path: cli.config.clone(),
      debug: cli.debug,
   };
   let g = GLOBALS.get_or_init(|| globals);

   if cli.check {
      let loaded = app::builder(g).load();
      return match loaded {
         Ok(cfg) => match app::settings_for(Some(&cfg), &g.cli, &Table::new()) {
            Ok(_) => {
               let path = cfg.path().map_or_else(|| "(built-in)".into(), |p| p.display().to_string());
               println!("config OK: {path}");
               ExitCode::SUCCESS
            }
            Err(e) => {
               eprintln!("config error: {e}");
               ExitCode::FAILURE
            }
         },
         Err(e) => {
            eprintln!("config error: {e}");
            ExitCode::FAILURE
         }
      };
   }

   match katatui::run::<app::KavaApp>() {
      Ok(()) => ExitCode::SUCCESS,
      Err(e) => {
         eprintln!("kava: {e}");
         ExitCode::FAILURE
      }
   }
}
