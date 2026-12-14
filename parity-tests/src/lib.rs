//! Safe wrapper over the C reference (`cavacore.c`), for parity tests only.
//!
//! FFTW's planner is not thread-safe and cargo runs tests in parallel, so every C call goes
//! through one global lock.

#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code)]

mod ffi {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}

use std::ffi::CStr;
use std::sync::Mutex;

static FFTW: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    FFTW.lock().unwrap_or_else(|e| e.into_inner())
}

/// Arguments of `cava_init`.
#[derive(Clone, Copy, Debug)]
pub struct CavaParams {
    pub bars: i32,
    pub rate: u32,
    pub channels: i32,
    pub autosens: bool,
    pub noise_reduction: f64,
    pub low: i32,
    pub high: i32,
}

/// The C plan.
pub struct CavaRef {
    plan: *mut ffi::cava_plan,
    outputs: usize,
}

// The plan is only touched through &mut self and the global lock.
unsafe impl Send for CavaRef {}

impl CavaRef {
    /// `cava_init`; `Err` carries cava's error message.
    pub fn new(p: CavaParams) -> Result<Self, String> {
        let _g = lock();
        let plan = unsafe {
            ffi::cava_init(p.bars, p.rate, p.channels, p.autosens as i32, p.noise_reduction, p.low, p.high)
        };
        assert!(!plan.is_null(), "cava_init returned null");
        let status = unsafe { (*plan).status };
        if status != 0 {
            let msg = unsafe { CStr::from_ptr((*plan).error_message.as_ptr()) }
                .to_string_lossy()
                .trim()
                .to_string();
            // On error cava_init returns before allocating anything else.
            unsafe { libc_free(plan.cast()) };
            return Err(msg);
        }
        Ok(Self { plan, outputs: (p.bars * p.channels) as usize })
    }

    /// `cava_execute` on samples already on the int16 scale.
    pub fn execute(&mut self, input: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; self.outputs];
        let mut input = input.to_vec();
        let _g = lock();
        unsafe { ffi::cava_execute(input.as_mut_ptr(), input.len() as i32, out.as_mut_ptr(), self.plan) };
        out
    }

    fn plan(&self) -> &ffi::cava_plan {
        unsafe { &*self.plan }
    }

    fn bars(&self) -> usize {
        self.plan().number_of_bars as usize
    }

    /// `cut_off_frequency`, `bars + 1` values.
    pub fn cut_off_frequency(&self) -> Vec<f32> {
        unsafe { std::slice::from_raw_parts(self.plan().cut_off_frequency, self.bars() + 1) }.to_vec()
    }

    /// `FFTbuffer_lower_cut_off` / `FFTbuffer_upper_cut_off` for each bar.
    pub fn bins(&self) -> (Vec<i32>, Vec<i32>) {
        let n = self.bars();
        unsafe {
            (
                std::slice::from_raw_parts(self.plan().FFTbuffer_lower_cut_off, n).to_vec(),
                std::slice::from_raw_parts(self.plan().FFTbuffer_upper_cut_off, n).to_vec(),
            )
        }
    }

    /// `eq` for each bar.
    pub fn eq(&self) -> Vec<f64> {
        unsafe { std::slice::from_raw_parts(self.plan().eq, self.bars()) }.to_vec()
    }

    /// Bars that read the bass FFT.
    pub fn bass_bars(&self) -> usize {
        self.plan().bass_cut_off_bar as usize
    }

    /// Autosens gain.
    pub fn sens(&self) -> f64 {
        self.plan().sens
    }

    /// Framerate estimate.
    pub fn framerate(&self) -> f64 {
        self.plan().framerate
    }
}

impl Drop for CavaRef {
    fn drop(&mut self) {
        let _g = lock();
        unsafe {
            ffi::cava_destroy(self.plan);
            libc_free(self.plan.cast());
        }
    }
}

extern "C" {
    #[link_name = "free"]
    fn libc_free(ptr: *mut std::ffi::c_void);
}
