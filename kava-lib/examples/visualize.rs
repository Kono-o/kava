use kava_lib::{Backend, Kava};
use std::path::PathBuf;
use std::time::Duration;

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/kava.fifo".into());

    let mut kava = Kava::new(Backend::Fifo(PathBuf::from(&path)))
        .expect("failed to start kava");

    // Override some defaults
    kava.set_bars(48);
    kava.set_cutoffs(60.0, 12000.0).unwrap();
    kava.set_gravity(0.7);
    kava.set_integral(0.9);

    println!("Listening on {} — press Ctrl+C to stop", path);
    println!("Sample rate: {} Hz, channels: {:?}", kava.sample_rate(), kava.channels());
    println!("Bars: {}, cutoffs: {}–{} Hz", kava.bars(), kava.low_cutoff_hz(), kava.high_cutoff_hz());
    println!();

    loop {
        let frame = kava.latest_frame();
        if frame.bands.is_empty() {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        // Render a simple bar chart
        let max_height = 20;
        let bar_count = frame.bands.len();

        for row in (0..max_height).rev() {
            print!("{:3} | ", row);
            for band in &frame.bands {
                let height = (band.value * max_height as f32) as usize;
                if height > row {
                    print!(" ███");
                } else {
                    print!("    ");
                }
            }
            println!();
        }

        print!("    +");
        for _ in 0..bar_count {
            print!("────");
        }
        println!();

        // Print frequency labels for a few bands
        print!("     ");
        for band in frame.bands.iter().step_by(4) {
            print!("{:>4.0}", (band.freq_lo + band.freq_hi) / 2.0);
        }
        println!();

        // Print stats
        println!("RMS: {:.4} | autosens: {:.2} | silent: {}",
            frame.rms, frame.autosens_gain, frame.silent);

        std::thread::sleep(Duration::from_millis(100));
    }
}
