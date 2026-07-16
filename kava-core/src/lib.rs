use std::f64::consts::PI;
use std::fmt;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

/// Number of audio channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelCount {
    Mono,
    Stereo,
}

impl ChannelCount {
    pub fn as_int(self) -> usize {
        match self {
            ChannelCount::Mono => 1,
            ChannelCount::Stereo => 2,
        }
    }
}

/// Which channel a band belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Channel {
    Left,
    Right,
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum AnalyzerError {
    #[error("number of bars must be at least 1")]
    InvalidBarCount,
    #[error("sample rate must be between 1 and 384000 Hz, got {0}")]
    InvalidSampleRate(u32),
    #[error("low_cutoff_hz ({low}) must be less than high_cutoff_hz ({high})")]
    InvalidCutoffOrder { low: f32, high: f32 },
    #[error(
        "high_cutoff_hz ({high}) exceeds Nyquist frequency ({nyquist}) for sample rate {rate}"
    )]
    CutoffExceedsNyquist {
        high: f32,
        nyquist: f32,
        rate: u32,
    },
    #[error(
        "number of bars ({bars}) too high for FFT resolution at this sample rate (max {max})"
    )]
    TooManyBars { bars: usize, max: usize },
}

/// Per-frequency-band data.
#[derive(Clone, Copy, Debug)]
pub struct BandValue {
    pub freq_lo: f32,
    pub freq_hi: f32,
    pub value: f32,
    pub raw_magnitude: f32,
    pub value_db: f32,
    pub peak: f32,
    pub falling: bool,
}

/// One analyzed frame of audio-visualization data.
#[derive(Clone, Debug)]
pub struct Frame {
    pub bands: Vec<BandValue>,
    pub rms: f32,
    pub silent: bool,
    pub channels: ChannelCount,
    pub autosens_gain: f64,
}

impl Frame {
    pub fn channel_bands(&self, channel: Channel) -> &[BandValue] {
        let count = self.bands.len() / self.channels.as_int();
        match channel {
            Channel::Left => &self.bands[..count],
            Channel::Right => {
                assert_eq!(
                    self.channels,
                    ChannelCount::Stereo,
                    "channel_bands(Right) called on mono frame"
                );
                &self.bands[count..]
            }
        }
    }
}

/// The DSP analyzer — ported from cavacore.c.
pub struct Analyzer {
    number_of_bars: usize,
    audio_channels: ChannelCount,
    rate: u32,
    autosens: bool,
    noise_reduction: f64,
    low_cutoff_hz: f32,
    high_cutoff_hz: f32,
    bass_cutoff_hz: f32,
    gravity: f64,
    integral: f64,

    fft_bass_buffer_size: usize,
    fft_buffer_size: usize,
    input_buffer_size: usize,
    bass_cut_off_bar: usize,
    sens: f64,
    sens_init: bool,
    framerate: f64,
    frame_skip: i64,

    fft_bass_planner: Option<Arc<dyn RealToComplex<f64>>>,
    fft_planner: Option<Arc<dyn RealToComplex<f64>>>,

    in_bass_l: Vec<f64>,
    in_bass_l_raw: Vec<f64>,
    out_bass_l: Vec<Complex<f64>>,
    in_l: Vec<f64>,
    in_l_raw: Vec<f64>,
    out_l: Vec<Complex<f64>>,

    in_bass_r: Option<Vec<f64>>,
    in_bass_r_raw: Option<Vec<f64>>,
    out_bass_r: Option<Vec<Complex<f64>>>,
    in_r: Option<Vec<f64>>,
    in_r_raw: Option<Vec<f64>>,
    out_r: Option<Vec<Complex<f64>>>,

    bass_multiplier: Vec<f64>,
    multiplier: Vec<f64>,
    input_buffer: Vec<f64>,

    fftbuffer_lower_cut_off: Vec<usize>,
    fftbuffer_upper_cut_off: Vec<usize>,
    eq: Vec<f64>,
    cut_off_frequency: Vec<f32>,

    cava_fall: Vec<f64>,
    cava_mem: Vec<f64>,
    cava_peak: Vec<f64>,
    prev_cava_out: Vec<f64>,
}

impl Analyzer {
    pub fn new(sample_rate: u32, channels: ChannelCount) -> Result<Self, AnalyzerError> {
        Self::new_with_params(sample_rate, channels, 32, 50.0, 8000.0, true, 0.77, 100.0)
    }

    fn new_with_params(
        sample_rate: u32,
        channels: ChannelCount,
        number_of_bars: usize,
        low_cutoff_hz: f32,
        high_cutoff_hz: f32,
        autosens: bool,
        noise_reduction: f64,
        bass_cutoff_hz: f32,
    ) -> Result<Self, AnalyzerError> {
        if sample_rate < 1 || sample_rate > 384000 {
            return Err(AnalyzerError::InvalidSampleRate(sample_rate));
        }
        if number_of_bars < 1 {
            return Err(AnalyzerError::InvalidBarCount);
        }
        if low_cutoff_hz >= high_cutoff_hz {
            return Err(AnalyzerError::InvalidCutoffOrder {
                low: low_cutoff_hz,
                high: high_cutoff_hz,
            });
        }
        if high_cutoff_hz > sample_rate as f32 / 2.0 {
            return Err(AnalyzerError::CutoffExceedsNyquist {
                high: high_cutoff_hz,
                nyquist: sample_rate as f32 / 2.0,
                rate: sample_rate,
            });
        }

        let mut fft_buffer_size: usize = 512;
        if sample_rate > 8125 && sample_rate <= 16250 {
            fft_buffer_size *= 2;
        } else if sample_rate > 16250 && sample_rate <= 32500 {
            fft_buffer_size *= 4;
        } else if sample_rate > 32500 && sample_rate <= 75000 {
            fft_buffer_size *= 8;
        } else if sample_rate > 75000 && sample_rate <= 150000 {
            fft_buffer_size *= 16;
        } else if sample_rate > 150000 && sample_rate <= 300000 {
            fft_buffer_size *= 32;
        } else if sample_rate > 300000 {
            fft_buffer_size *= 64;
        }

        if number_of_bars > fft_buffer_size / 2 + 1 {
            return Err(AnalyzerError::TooManyBars {
                bars: number_of_bars,
                max: fft_buffer_size / 2 + 1,
            });
        }

        let fft_bass_buffer_size = fft_buffer_size * 2;
        let n_ch = channels.as_int();
        let input_buffer_size = fft_bass_buffer_size * n_ch;

        let mut planner: RealFftPlanner<f64> = RealFftPlanner::new();
        let fft_bass = planner.plan_fft_forward(fft_bass_buffer_size);
        let fft_mid = planner.plan_fft_forward(fft_buffer_size);

        let bass_multiplier: Vec<f64> = (0..fft_bass_buffer_size)
            .map(|i| {
                0.5 * (1.0 - (2.0 * PI * i as f64 / (fft_bass_buffer_size - 1) as f64).cos())
            })
            .collect();
        let multiplier: Vec<f64> = (0..fft_buffer_size)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / (fft_buffer_size - 1) as f64).cos()))
            .collect();

        let mut a = Analyzer {
            number_of_bars,
            audio_channels: channels,
            rate: sample_rate,
            autosens,
            noise_reduction,
            low_cutoff_hz,
            high_cutoff_hz,
            bass_cutoff_hz,
            gravity: 1.5,
            integral: 1.0,
            fft_bass_buffer_size,
            fft_buffer_size,
            input_buffer_size,
            bass_cut_off_bar: 0,
            sens: 1.0,
            sens_init: true,
            framerate: 75.0,
            frame_skip: 1,
            fft_bass_planner: Some(fft_bass),
            fft_planner: Some(fft_mid),
            in_bass_l: vec![0.0; fft_bass_buffer_size],
            in_bass_l_raw: vec![0.0; fft_bass_buffer_size],
            out_bass_l: vec![Complex::new(0.0, 0.0); fft_bass_buffer_size / 2 + 1],
            in_l: vec![0.0; fft_buffer_size],
            in_l_raw: vec![0.0; fft_buffer_size],
            out_l: vec![Complex::new(0.0, 0.0); fft_buffer_size / 2 + 1],
            in_bass_r: None,
            in_bass_r_raw: None,
            out_bass_r: None,
            in_r: None,
            in_r_raw: None,
            out_r: None,
            bass_multiplier,
            multiplier,
            input_buffer: vec![0.0; input_buffer_size],
            fftbuffer_lower_cut_off: vec![0; number_of_bars + 1],
            fftbuffer_upper_cut_off: vec![0; number_of_bars + 1],
            eq: vec![0.0; number_of_bars + 1],
            cut_off_frequency: vec![0.0; number_of_bars + 1],
            cava_fall: vec![0.0; number_of_bars * n_ch],
            cava_mem: vec![0.0; number_of_bars * n_ch],
            cava_peak: vec![0.0; number_of_bars * n_ch],
            prev_cava_out: vec![0.0; number_of_bars * n_ch],
        };

        if channels == ChannelCount::Stereo {
            a.in_bass_r = Some(vec![0.0; fft_bass_buffer_size]);
            a.in_bass_r_raw = Some(vec![0.0; fft_bass_buffer_size]);
            a.out_bass_r = Some(vec![Complex::new(0.0, 0.0); fft_bass_buffer_size / 2 + 1]);
            a.in_r = Some(vec![0.0; fft_buffer_size]);
            a.in_r_raw = Some(vec![0.0; fft_buffer_size]);
            a.out_r = Some(vec![Complex::new(0.0, 0.0); fft_buffer_size / 2 + 1]);
        }

        a.recompute_init();
        Ok(a)
    }

    /// Port of cava_init's cutoff/EQ computation.
    fn recompute_init(&mut self) {
        let number_of_bars = self.number_of_bars;
        let lower_cut_off = self.low_cutoff_hz as i32;
        let upper_cut_off = self.high_cutoff_hz as i32;
        let bass_cut_off = self.bass_cutoff_hz as i32;

        let frequency_constant = (lower_cut_off as f64 / upper_cut_off as f64).log10()
            / (1.0 / (number_of_bars as f64 + 1.0) - 1.0);

        let mut relative_cut_off = vec![0.0f32; number_of_bars + 1];

        self.bass_cut_off_bar = 0;
        let mut first_bar = true;

        let min_bandwidth = self.rate as f32 / self.fft_bass_buffer_size as f32;

        for n in 0..=number_of_bars {
            let bar_distribution_coefficient = frequency_constant * -1.0
                + (n as f64 + 1.0) / (number_of_bars as f64 + 1.0) * frequency_constant;
            self.cut_off_frequency[n] =
                (upper_cut_off as f64 * 10.0f64.powf(bar_distribution_coefficient)) as f32;

            if n > 0 {
                if self.cut_off_frequency[n - 1] >= self.cut_off_frequency[n] {
                    self.cut_off_frequency[n] = self.cut_off_frequency[n - 1] + min_bandwidth;
                }
            }

            relative_cut_off[n] = self.cut_off_frequency[n] / (self.rate as f32 / 2.0);

            if (self.cut_off_frequency[n] as i32) < bass_cut_off {
                // BASS
                self.fftbuffer_lower_cut_off[n] =
                    (relative_cut_off[n] * (self.fft_bass_buffer_size / 2) as f32) as usize;
                self.bass_cut_off_bar += 1;
                if self.bass_cut_off_bar > 1 {
                    first_bar = false;
                }

                if self.fftbuffer_lower_cut_off[n] > self.fft_bass_buffer_size / 2 {
                    self.fftbuffer_lower_cut_off[n] = self.fft_bass_buffer_size / 2;
                }
            } else {
                // MID + TREBLE
                self.fftbuffer_lower_cut_off[n] =
                    (relative_cut_off[n] * (self.fft_buffer_size / 2) as f32).ceil() as usize;
                if n == self.bass_cut_off_bar {
                    first_bar = true;
                    if n > 0 {
                        self.fftbuffer_upper_cut_off[n - 1] = (relative_cut_off[n]
                            * (self.fft_bass_buffer_size / 2) as f32
                            - 1.0) as usize;
                    }
                } else {
                    first_bar = false;
                }

                if self.fftbuffer_lower_cut_off[n] > self.fft_buffer_size / 2 {
                    self.fftbuffer_lower_cut_off[n] = self.fft_buffer_size / 2;
                }
            }

            if n > 0 {
                if !first_bar {
                    self.fftbuffer_upper_cut_off[n - 1] =
                        self.fftbuffer_lower_cut_off[n] - 1;

                    if self.fftbuffer_lower_cut_off[n]
                        <= self.fftbuffer_lower_cut_off[n - 1]
                    {
                        let room_for_more = if n < self.bass_cut_off_bar {
                            self.fftbuffer_lower_cut_off[n - 1] + 1
                                < self.fft_bass_buffer_size / 2 + 1
                        } else {
                            self.fftbuffer_lower_cut_off[n - 1] + 1
                                < self.fft_buffer_size / 2 + 1
                        };

                        if room_for_more {
                            self.fftbuffer_lower_cut_off[n] =
                                self.fftbuffer_lower_cut_off[n - 1] + 1;
                            self.fftbuffer_upper_cut_off[n - 1] =
                                self.fftbuffer_lower_cut_off[n] - 1;
                        }
                    }
                } else {
                    if self.fftbuffer_upper_cut_off[n - 1]
                        < self.fftbuffer_lower_cut_off[n - 1]
                    {
                        self.fftbuffer_upper_cut_off[n - 1] =
                            self.fftbuffer_lower_cut_off[n - 1] + 1;
                    }
                }
            }

            if n < self.bass_cut_off_bar {
                relative_cut_off[n] = self.fftbuffer_lower_cut_off[n] as f32
                    / (self.fft_bass_buffer_size / 2) as f32;
            } else {
                relative_cut_off[n] = self.fftbuffer_lower_cut_off[n] as f32
                    / (self.fft_buffer_size / 2) as f32;
            }
            self.cut_off_frequency[n] = relative_cut_off[n] * (self.rate as f32 / 2.0);
        }

        for n in 0..number_of_bars {
            self.eq[n] = 1.0 / 2.0f64.powi(28);
            self.eq[n] *= (self.cut_off_frequency[n + 1] as f64).powf(0.85);

            if n < self.bass_cut_off_bar {
                self.eq[n] /= (self.fft_bass_buffer_size as f64).log2();
            } else {
                self.eq[n] /= (self.fft_buffer_size as f64).log2();
            }

            self.eq[n] /= (self.fftbuffer_upper_cut_off[n] - self.fftbuffer_lower_cut_off[n]
                + 1) as f64;
        }
    }

    // --- Getters ---

    pub fn bars(&self) -> usize {
        self.number_of_bars
    }
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
    pub fn channels(&self) -> ChannelCount {
        self.audio_channels
    }
    pub fn low_cutoff_hz(&self) -> f32 {
        self.low_cutoff_hz
    }
    pub fn high_cutoff_hz(&self) -> f32 {
        self.high_cutoff_hz
    }
    pub fn noise_reduction(&self) -> f64 {
        self.noise_reduction
    }
    pub fn autosens(&self) -> bool {
        self.autosens
    }
    pub fn gravity(&self) -> f64 {
        self.gravity
    }
    pub fn integral(&self) -> f64 {
        self.integral
    }
    pub fn bass_cutoff_hz(&self) -> f32 {
        self.bass_cutoff_hz
    }

    // --- Cheap setters ---

    pub fn set_noise_reduction(&mut self, value: f64) {
        self.noise_reduction = value;
    }
    pub fn set_autosens(&mut self, enabled: bool) {
        self.autosens = enabled;
    }
    pub fn set_gravity(&mut self, value: f64) {
        self.gravity = value;
    }
    pub fn set_integral(&mut self, value: f64) {
        self.integral = value;
    }

    // --- Expensive setters ---

    pub fn set_bars(&mut self, bars: usize) -> Result<(), AnalyzerError> {
        if bars < 1 {
            return Err(AnalyzerError::InvalidBarCount);
        }
        if bars > self.fft_buffer_size / 2 + 1 {
            return Err(AnalyzerError::TooManyBars {
                bars,
                max: self.fft_buffer_size / 2 + 1,
            });
        }

        let n_ch = self.audio_channels.as_int();
        self.number_of_bars = bars;
        self.eq = vec![0.0; bars + 1];
        self.cut_off_frequency = vec![0.0; bars + 1];
        self.fftbuffer_lower_cut_off = vec![0; bars + 1];
        self.fftbuffer_upper_cut_off = vec![0; bars + 1];
        self.cava_fall = vec![0.0; bars * n_ch];
        self.cava_mem = vec![0.0; bars * n_ch];
        self.cava_peak = vec![0.0; bars * n_ch];
        self.prev_cava_out = vec![0.0; bars * n_ch];
        self.recompute_init();
        Ok(())
    }

    pub fn set_cutoffs(&mut self, low_hz: f32, high_hz: f32) -> Result<(), AnalyzerError> {
        if low_hz >= high_hz {
            return Err(AnalyzerError::InvalidCutoffOrder {
                low: low_hz,
                high: high_hz,
            });
        }
        if high_hz > self.rate as f32 / 2.0 {
            return Err(AnalyzerError::CutoffExceedsNyquist {
                high: high_hz,
                nyquist: self.rate as f32 / 2.0,
                rate: self.rate,
            });
        }
        self.low_cutoff_hz = low_hz;
        self.high_cutoff_hz = high_hz;
        self.recompute_init();
        Ok(())
    }

    pub fn set_bass_cutoff(&mut self, hz: f32) -> Result<(), AnalyzerError> {
        if hz < 1.0 {
            return Err(AnalyzerError::InvalidCutoffOrder {
                low: hz,
                high: self.high_cutoff_hz,
            });
        }
        self.bass_cutoff_hz = hz;
        self.recompute_init();
        Ok(())
    }

    pub fn set_format(
        &mut self,
        sample_rate: u32,
        channels: ChannelCount,
    ) -> Result<(), AnalyzerError> {
        let old_bars = self.number_of_bars;
        let old_low = self.low_cutoff_hz;
        let old_high = self.high_cutoff_hz;
        let old_autosens = self.autosens;
        let old_noise = self.noise_reduction;
        let old_bass = self.bass_cutoff_hz;
        let old_gravity = self.gravity;
        let old_integral = self.integral;

        *self = Self::new_with_params(
            sample_rate,
            channels,
            old_bars,
            old_low,
            old_high,
            old_autosens,
            old_noise,
            old_bass,
        )?;
        self.gravity = old_gravity;
        self.integral = old_integral;
        Ok(())
    }

    /// Port of cava_execute. Push interleaved f32 samples, get a Frame.
    pub fn process(&mut self, samples: &[f32]) -> Option<Frame> {
        let new_samples = samples.len().min(self.input_buffer_size);
        let n_ch = self.audio_channels.as_int();

        let mut silence = true;
        if new_samples > 0 {
            self.framerate -= self.framerate / 64.0;
            self.framerate +=
                (self.rate as f64 * self.frame_skip as f64) / (new_samples as f64 / n_ch as f64)
                    / 64.0;
            self.frame_skip = 1;

            for n in (new_samples..self.input_buffer_size).rev() {
                self.input_buffer[n] = self.input_buffer[n - new_samples];
            }

            for n in 0..new_samples {
                self.input_buffer[new_samples - n - 1] = samples[n] as f64;
                if samples[n] != 0.0 {
                    silence = false;
                }
            }
        } else {
            self.frame_skip += 1;
        }

        // Fill bass, mid and treble buffers
        if self.audio_channels == ChannelCount::Stereo {
            for n in 0..self.fft_bass_buffer_size {
                self.in_bass_r_raw.as_mut().unwrap()[n] = self.input_buffer[n * 2];
                self.in_bass_l_raw[n] = self.input_buffer[n * 2 + 1];
            }
            for n in 0..self.fft_buffer_size {
                self.in_r_raw.as_mut().unwrap()[n] = self.input_buffer[n * 2];
                self.in_l_raw[n] = self.input_buffer[n * 2 + 1];
            }
        } else {
            for n in 0..self.fft_bass_buffer_size {
                self.in_bass_l_raw[n] = self.input_buffer[n];
            }
            for n in 0..self.fft_buffer_size {
                self.in_l_raw[n] = self.input_buffer[n];
            }
        }

        // Hann Window
        for i in 0..self.fft_bass_buffer_size {
            self.in_bass_l[i] = self.bass_multiplier[i] * self.in_bass_l_raw[i];
            if self.audio_channels == ChannelCount::Stereo {
                self.in_bass_r.as_mut().unwrap()[i] =
                    self.bass_multiplier[i] * self.in_bass_r_raw.as_ref().unwrap()[i];
            }
        }
        for i in 0..self.fft_buffer_size {
            self.in_l[i] = self.multiplier[i] * self.in_l_raw[i];
            if self.audio_channels == ChannelCount::Stereo {
                self.in_r.as_mut().unwrap()[i] =
                    self.multiplier[i] * self.in_r_raw.as_ref().unwrap()[i];
            }
        }

        // Execute FFT
        let _ = self
            .fft_bass_planner
            .as_ref()
            .unwrap()
            .process(&mut self.in_bass_l, &mut self.out_bass_l);
        let _ = self
            .fft_planner
            .as_ref()
            .unwrap()
            .process(&mut self.in_l, &mut self.out_l);
        if self.audio_channels == ChannelCount::Stereo {
            let _ = self.fft_bass_planner.as_ref().unwrap().process(
                self.in_bass_r.as_mut().unwrap(),
                self.out_bass_r.as_mut().unwrap(),
            );
            let _ = self.fft_planner.as_ref().unwrap().process(
                self.in_r.as_mut().unwrap(),
                self.out_r.as_mut().unwrap(),
            );
        }

        // Separate frequency bands
        let mut cava_out = vec![0.0f64; self.number_of_bars * n_ch];
        for n in 0..self.number_of_bars {
            let mut temp_l: f64 = 0.0;
            let mut temp_r: f64 = 0.0;

            for i in self.fftbuffer_lower_cut_off[n]..=self.fftbuffer_upper_cut_off[n] {
                if n < self.bass_cut_off_bar {
                    temp_l += self.out_bass_l[i].norm();
                    if self.audio_channels == ChannelCount::Stereo {
                        temp_r += self.out_bass_r.as_ref().unwrap()[i].norm();
                    }
                } else {
                    temp_l += self.out_l[i].norm();
                    if self.audio_channels == ChannelCount::Stereo {
                        temp_r += self.out_r.as_ref().unwrap()[i].norm();
                    }
                }
            }

            temp_l *= self.eq[n];
            cava_out[n] = temp_l;

            if self.audio_channels == ChannelCount::Stereo {
                temp_r *= self.eq[n];
                cava_out[n + self.number_of_bars] = temp_r;
            }
        }

        // Apply autosens
        if self.autosens {
            for n in 0..self.number_of_bars * n_ch {
                cava_out[n] *= self.sens;
            }
        }

        let raw_magnitudes: Vec<f64> = cava_out.clone();

        // Smoothing
        let mut overshoot = false;
        let framerate_mod = 66.0 / self.framerate;
        let gravity_mod = framerate_mod.powf(2.5) * 2.0 / self.noise_reduction * self.gravity;
        let integral_mod = framerate_mod.powf(0.1);

        for n in 0..self.number_of_bars * n_ch {
            if cava_out[n] < self.prev_cava_out[n] && self.noise_reduction > 0.1 {
                cava_out[n] = self.cava_peak[n]
                    * (1.0 - self.cava_fall[n] * self.cava_fall[n] * gravity_mod);
                if cava_out[n] < 0.0 {
                    cava_out[n] = 0.0;
                }
                self.cava_fall[n] += 0.028;
            } else {
                self.cava_peak[n] = cava_out[n];
                self.cava_fall[n] = 0.0;
            }
            self.prev_cava_out[n] = cava_out[n];

            cava_out[n] =
                self.cava_mem[n] * self.noise_reduction / integral_mod + cava_out[n];
            self.cava_mem[n] = cava_out[n];

            if self.autosens {
                if cava_out[n] > 1.0 {
                    overshoot = true;
                    cava_out[n] = 1.0;
                }
            }
        }

        if self.autosens {
            if overshoot {
                self.sens *= 1.0 - 0.02 * framerate_mod;
                self.sens_init = false;
            } else if !silence {
                self.sens *= 1.0 + 0.001 * framerate_mod * self.autosens as i32 as f64;
                if self.sens_init {
                    self.sens *= 1.0 + 0.1 * framerate_mod;
                }
            }
        }

        // Build Frame
        let mut bands = Vec::with_capacity(self.number_of_bars * n_ch);
        let total_bars = self.number_of_bars * n_ch;
        for n in 0..total_bars {
            let bar_index = n % self.number_of_bars;
            let value = cava_out[n] as f32;
            let raw_mag = raw_magnitudes[n] as f32;
            let peak = self.cava_peak[n] as f32;
            let falling = self.prev_cava_out[n] < self.cava_peak[n]
                || (self.cava_fall[n] > 0.0 && self.noise_reduction > 0.1);

            bands.push(BandValue {
                freq_lo: if bar_index == 0 {
                    self.low_cutoff_hz
                } else {
                    self.cut_off_frequency[bar_index - 1]
                },
                freq_hi: self.cut_off_frequency[bar_index],
                value,
                raw_magnitude: raw_mag,
                value_db: 20.0 * (value.max(f32::EPSILON)).log10(),
                peak,
                falling,
            });
        }

        let mut sum_sq = 0.0f64;
        for &s in samples {
            let v = s as f64;
            sum_sq += v * v;
        }
        let rms = if !samples.is_empty() {
            (sum_sq / samples.len() as f64).sqrt() as f32
        } else {
            0.0
        };

        Some(Frame {
            bands,
            rms,
            silent: silence,
            channels: self.audio_channels,
            autosens_gain: self.sens,
        })
    }
}

impl fmt::Debug for Analyzer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Analyzer")
            .field("bars", &self.number_of_bars)
            .field("sample_rate", &self.rate)
            .field("channels", &self.audio_channels)
            .field("autosens", &self.autosens)
            .field("sens", &self.sens)
            .field("framerate", &self.framerate)
            .field("noise_reduction", &self.noise_reduction)
            .field("low_cutoff_hz", &self.low_cutoff_hz)
            .field("high_cutoff_hz", &self.high_cutoff_hz)
            .field("bass_cutoff_hz", &self.bass_cutoff_hz)
            .field("gravity", &self.gravity)
            .field("integral", &self.integral)
            .finish()
    }
}
