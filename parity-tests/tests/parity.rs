use kava_core::{Analyzer, ChannelCount};
use parity_tests::CavaRef;
use std::f64::consts::PI;

const EPSILON: f64 = 1e-4;

fn compare_outputs(c_out: &[f64], r_out: &[kava_core::BandValue], label: &str) {
    assert_eq!(
        c_out.len(),
        r_out.len(),
        "{label}: output length mismatch: C={} Rust={}",
        c_out.len(),
        r_out.len()
    );
    for (i, (c_val, r_val)) in c_out.iter().zip(r_out.iter()).enumerate() {
        let diff = (c_val - r_val.value as f64).abs();
        let rel = if c_val.abs() > 1e-10 {
            diff / c_val.abs()
        } else {
            diff
        };
        assert!(
            rel < EPSILON || diff < EPSILON,
            "{label}: band {i} mismatch: C={c_val:.10} Rust={:.10} (diff={diff:.2e}, rel={rel:.2e})",
            r_val.value,
        );
    }
}

fn generate_sine(freq: f64, sample_rate: f64, num_samples: usize, amplitude: f64) -> Vec<f64> {
    (0..num_samples)
        .map(|i| amplitude * (2.0 * PI * freq * i as f64 / sample_rate).sin())
        .collect()
}

fn generate_white_noise(num_samples: usize, amplitude: f64) -> Vec<f64> {
    // Deterministic "random" using a simple LCG
    let mut state: u64 = 12345;
    (0..num_samples)
        .map(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let val = ((state >> 33) as i32) as f64 / (i32::MAX as f64);
            val * amplitude
        })
        .collect()
}

fn run_parity_test(
    sample_rate: u32,
    channels: ChannelCount,
    bars: usize,
    low_hz: f32,
    high_hz: f32,
    autosens: bool,
    noise_reduction: f64,
    frames: Vec<Vec<f64>>,
    label: &str,
) {
    let n_ch = channels.as_int();
    let mut c_ref = CavaRef::new(
        bars as i32,
        sample_rate as i32,
        n_ch as i32,
        if autosens { 1 } else { 0 },
        noise_reduction,
        low_hz as i32,
        high_hz as i32,
    );

    let mut analyzer = Analyzer::new(sample_rate, channels).unwrap();
    if bars != 32 {
        analyzer.set_bars(bars).unwrap();
    }
    if low_hz != 50.0 || high_hz != 8000.0 {
        analyzer.set_cutoffs(low_hz, high_hz).unwrap();
    }
    if !autosens {
        analyzer.set_autosens(false);
    }
    if (noise_reduction - 0.77).abs() > 1e-10 {
        analyzer.set_noise_reduction(noise_reduction);
    }

    for (frame_idx, frame_data) in frames.iter().enumerate() {
        // Feed to C reference (f64)
        let c_out = c_ref.execute(frame_data);

        // Feed to Rust Analyzer (convert to f32)
        let f32_input: Vec<f32> = frame_data.iter().map(|&v| v as f32).collect();
        let r_frame = analyzer.process(&f32_input).unwrap();

        compare_outputs(&c_out, &r_frame.bands, &format!("{label} frame {frame_idx}"));
    }
}

#[test]
fn parity_silence_mono() {
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        vec![vec![0.0; 1024]; 50],
        "silence_mono",
    );
}

#[test]
fn parity_silence_stereo() {
    let mut frames = Vec::new();
    for _ in 0..50 {
        let mut frame = Vec::new();
        for _ in 0..512 {
            frame.push(0.0);
            frame.push(0.0);
        }
        frames.push(frame);
    }
    run_parity_test(
        44100,
        ChannelCount::Stereo,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "silence_stereo",
    );
}

#[test]
fn parity_bass_sine_mono() {
    let sample_rate = 44100.0;
    let frames: Vec<Vec<f64>> = (0..60)
        .map(|_| generate_sine(80.0, sample_rate, 1024, 16000.0))
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "bass_sine_80hz_mono",
    );
}

#[test]
fn parity_treble_sine_mono() {
    let sample_rate = 44100.0;
    let frames: Vec<Vec<f64>> = (0..60)
        .map(|_| generate_sine(8000.0, sample_rate, 1024, 16000.0))
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "treble_sine_8000hz_mono",
    );
}

#[test]
fn parity_sine_sweep_mono() {
    let sample_rate = 44100.0;
    let frames: Vec<Vec<f64>> = (0..200)
        .map(|frame_idx| {
            let freq = 50.0 + (frame_idx as f64 / 200.0) * 9950.0;
            generate_sine(freq, sample_rate, 1024, 16000.0)
        })
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "sine_sweep_50_10000hz_mono",
    );
}

#[test]
fn parity_white_noise_mono() {
    let frames: Vec<Vec<f64>> = (0..100)
        .map(|_| generate_white_noise(1024, 8000.0))
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "white_noise_mono",
    );
}

#[test]
fn parity_loud_to_silence_mono() {
    let sample_rate = 44100.0;
    let mut frames: Vec<Vec<f64>> = (0..30)
        .map(|_| generate_sine(440.0, sample_rate, 1024, 16000.0))
        .collect();
    frames.extend((0..60).map(|_| vec![0.0; 1024]));
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "loud_to_silence_mono",
    );
}

#[test]
fn parity_stereo_sine() {
    let sample_rate = 44100.0;
    let frames: Vec<Vec<f64>> = (0..50)
        .map(|_| {
            let left = generate_sine(200.0, sample_rate, 512, 16000.0);
            let right = generate_sine(400.0, sample_rate, 512, 16000.0);
            left.into_iter()
                .zip(right)
                .flat_map(|(l, r)| [l, r])
                .collect()
        })
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Stereo,
        32,
        50.0,
        10000.0,
        true,
        0.77,
        frames,
        "stereo_sine",
    );
}

#[test]
fn parity_non_default_bars_and_cutoffs() {
    let sample_rate = 44100.0;
    let frames: Vec<Vec<f64>> = (0..50)
        .map(|_| generate_sine(500.0, sample_rate, 1024, 16000.0))
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Mono,
        16,
        100.0,
        5000.0,
        true,
        0.77,
        frames,
        "non_default_bars16_cutoffs_100_5000",
    );
}

#[test]
fn parity_no_autosens_mono() {
    let sample_rate = 44100.0;
    let frames: Vec<Vec<f64>> = (0..50)
        .map(|_| generate_sine(440.0, sample_rate, 1024, 16000.0))
        .collect();
    run_parity_test(
        44100,
        ChannelCount::Mono,
        32,
        50.0,
        10000.0,
        false,
        0.77,
        frames,
        "no_autosens_mono",
    );
}
