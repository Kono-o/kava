//! Print bars as text: `cargo run -p kava-lib --example print [backend]`.

use std::time::Duration;

use kava::{AnalyzerConfig, Kava, SourceConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
   let backend = std::env::args().nth(1).unwrap_or_else(|| "auto".into()).parse()?;
   let mut kava = Kava::open(SourceConfig { backend, ..Default::default() }, AnalyzerConfig { bars: 24, ..Default::default() })?;
   eprintln!("capturing from {}", kava.source().description);
   const LEVELS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
   for _ in 0..120 {
      std::thread::sleep(Duration::from_millis(16));
      let frame = kava.frame(60.0);
      let line: String = frame.left().iter().map(|&b| LEVELS[((b.clamp(0.0, 1.0)) * 8.0).round() as usize]).collect();
      eprint!("\r{line}");
   }
   eprintln!();
   Ok(())
}
