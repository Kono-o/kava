//! kava-core vs cavacore.c on identical input.

use kava_core::{Analyzer, ChannelCount, Config};
use parity_tests::{CavaParams, CavaRef};
use std::f64::consts::PI;

/// Relative tolerance for bar values; FFT implementations differ only in rounding.
const REL: f64 = 1e-6;
/// Absolute tolerance near zero.
const ABS: f64 = 1e-9;

fn pair(p: CavaParams) -> (CavaRef, Analyzer) {
    let c = CavaRef::new(p).expect("C init failed");
    let cfg = Config {
        sample_rate: p.rate,
        channels: ChannelCount::from_count(p.channels as usize).unwrap(),
        bars: p.bars as usize,
        low_cutoff: p.low as u32,
        high_cutoff: p.high as u32,
        autosens: p.autosens,
        noise_reduction: p.noise_reduction,
        ..Config::default()
    };
    let r = Analyzer::with_config(cfg).expect("Rust init failed");
    (c, r)
}

fn params() -> CavaParams {
    CavaParams { bars: 32, rate: 44_100, channels: 1, autosens: true, noise_reduction: 0.77, low: 50, high: 10_000 }
}

fn close(c: f64, r: f64) -> bool {
    let diff = (c - r).abs();
    diff <= ABS || diff <= REL * c.abs().max(r.abs())
}

fn check_plan(c: &CavaRef, r: &Analyzer, label: &str) {
    assert_eq!(c.cut_off_frequency(), r.band_edges(), "{label}: cut_off_frequency");
    let (lo, hi, eq, bass) = r.plan_internals();
    let (clo, chi) = c.bins();
    assert_eq!(clo, lo, "{label}: lower bins");
    assert_eq!(chi, hi, "{label}: upper bins");
    assert_eq!(c.bass_bars(), bass, "{label}: bass bars");
    assert_eq!(c.eq(), eq, "{label}: eq");
}

fn run(p: CavaParams, frames: &[Vec<f64>], label: &str) {
    let (mut c, mut r) = pair(p);
    check_plan(&c, &r, label);
    let mut nonzero = false;
    for (i, frame) in frames.iter().enumerate() {
        let co = c.execute(frame);
        let ro = r.process_raw(frame);
        assert_eq!(co.len(), ro.len());
        for (b, (&cv, &rv)) in co.iter().zip(ro).enumerate() {
            assert!(close(cv, rv), "{label}: frame {i} bar {b}: C={cv:.12e} Rust={rv:.12e}");
            nonzero |= cv != 0.0;
        }
        assert!(close(c.sens(), r.sensitivity()), "{label}: frame {i} sens");
        assert!(close(c.framerate(), r.framerate_estimate()), "{label}: frame {i} framerate");
    }
    let silent_input = frames.iter().all(|f| f.iter().all(|&s| s == 0.0));
    assert!(silent_input || nonzero, "{label}: test produced only zeros");
}

/// Continuous-phase sine chunks.
fn sine(freqs: &[f64], rate: f64, chunk: usize, n: usize, amp: f64) -> Vec<Vec<f64>> {
    let ch = freqs.len();
    (0..n)
        .map(|k| {
            (0..chunk)
                .flat_map(|i| {
                    let t = (k * chunk + i) as f64 / rate;
                    freqs.iter().map(move |f| amp * (2.0 * PI * f * t).sin()).collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn noise(len: usize, n: usize, amp: f64, seed: u64) -> Vec<Vec<f64>> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            (0..len)
                .map(|_| {
                    s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    ((s >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0) * amp
                })
                .collect()
        })
        .collect()
}

#[test]
fn silence_mono() {
    run(params(), &vec![vec![0.0; 1024]; 50], "silence mono");
}

#[test]
fn silence_stereo() {
    run(CavaParams { channels: 2, ..params() }, &vec![vec![0.0; 1024]; 50], "silence stereo");
}

#[test]
fn bass_80hz() {
    run(params(), &sine(&[80.0], 44_100.0, 735, 120, 16_000.0), "80 Hz");
}

#[test]
fn treble_8khz() {
    run(params(), &sine(&[8000.0], 44_100.0, 735, 120, 16_000.0), "8 kHz");
}

#[test]
fn sweep() {
    let frames: Vec<Vec<f64>> = (0..300)
        .map(|k| {
            let f = 50.0 + k as f64 / 300.0 * 9950.0;
            (0..735).map(|i| 12_000.0 * (2.0 * PI * f * i as f64 / 44_100.0).sin()).collect()
        })
        .collect();
    run(params(), &frames, "sweep");
}

#[test]
fn white_noise_levels() {
    for amp in [100.0, 4_000.0, 32_000.0] {
        run(params(), &noise(735, 150, amp, amp as u64), &format!("noise {amp}"));
    }
}

#[test]
fn loud_then_silence() {
    let mut frames = sine(&[440.0], 44_100.0, 735, 40, 30_000.0);
    frames.extend(std::iter::repeat_n(vec![0.0; 735], 120));
    frames.extend(sine(&[440.0], 44_100.0, 735, 40, 300.0));
    run(params(), &frames, "loud then silence");
}

#[test]
fn stereo_distinct_channels() {
    run(CavaParams { channels: 2, ..params() }, &sine(&[200.0, 3000.0], 44_100.0, 735, 120, 16_000.0), "stereo");
}

#[test]
fn stereo_noise_48k() {
    run(CavaParams { channels: 2, rate: 48_000, bars: 50, ..params() }, &noise(1600, 150, 9_000.0, 7), "stereo 48k");
}

#[test]
fn no_autosens() {
    run(CavaParams { autosens: false, ..params() }, &sine(&[440.0, ], 44_100.0, 735, 100, 16_000.0), "no autosens");
}

#[test]
fn bars_and_cutoffs() {
    for (bars, low, high) in [(16, 100, 5000), (1, 50, 10_000), (128, 20, 20_000), (200, 30, 16_000), (8, 400, 1000)] {
        let p = CavaParams { bars, low, high, ..params() };
        run(p, &noise(735, 60, 8_000.0, bars as u64), &format!("bars {bars} {low}-{high}"));
    }
}

#[test]
fn odd_sample_rates() {
    for (rate, high) in [(8_000, 3_900), (22_050, 10_000), (96_000, 20_000), (192_000, 20_000), (384_000, 20_000)] {
        let p = CavaParams { rate, high, ..params() };
        let chunk = (rate / 60) as usize;
        run(p, &noise(chunk, 40, 8_000.0, rate as u64), &format!("rate {rate}"));
    }
}

#[test]
fn noise_reduction_range() {
    for nr in [0.0, 0.1, 0.3, 0.95] {
        run(CavaParams { noise_reduction: nr, ..params() }, &noise(735, 80, 8_000.0, 3), &format!("nr {nr}"));
    }
}

#[test]
fn variable_chunks_and_skips() {
    let mut s = 99u64;
    let frames: Vec<Vec<f64>> = (0..200)
        .map(|_| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            let len = ((s >> 40) % 3000) as usize; // includes 0 (frame skip) and > buffer size
            noise(len, 1, 6_000.0, s).pop().unwrap()
        })
        .collect();
    run(CavaParams { channels: 2, ..params() }, &frames, "variable chunks");
}

#[test]
fn init_errors_match() {
    let bad = [
        CavaParams { rate: 0, ..params() },
        CavaParams { bars: 0, ..params() },
        CavaParams { bars: 3000, ..params() },
        CavaParams { low: 0, ..params() },
        CavaParams { low: 5000, high: 4000, ..params() },
        CavaParams { high: 30_000, ..params() },
    ];
    for p in bad {
        assert!(CavaRef::new(p).is_err(), "C accepted {p:?}");
        let cfg = Config {
            sample_rate: p.rate,
            bars: p.bars as usize,
            low_cutoff: p.low as u32,
            high_cutoff: p.high as u32,
            ..Config::default()
        };
        assert!(Analyzer::with_config(cfg).is_err(), "Rust accepted {p:?}");
    }
}
