#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

use std::ffi::CStr;

/// Safe wrapper around cava_init / cava_execute / cava_destroy.
pub struct CavaRef {
    plan: *mut cava_plan,
    num_bars: i32,
    channels: i32,
}

unsafe impl Send for CavaRef {}

impl CavaRef {
    pub fn new(
        number_of_bars: i32,
        rate: i32,
        channels: i32,
        autosens: i32,
        noise_reduction: f64,
        low_cut_off: i32,
        high_cut_off: i32,
    ) -> Self {
        let plan = unsafe {
            cava_init(
                number_of_bars,
                rate as u32,
                channels,
                autosens,
                noise_reduction,
                low_cut_off,
                high_cut_off,
            )
        };
        assert!(!plan.is_null(), "cava_init returned null");
        let status = unsafe { (*plan).status };
        assert_eq!(status, 0, "cava_init failed: {}", unsafe {
            CStr::from_ptr((*plan).error_message.as_ptr())
                .to_string_lossy()
        });
        CavaRef {
            plan,
            num_bars: number_of_bars,
            channels,
        }
    }

    /// Execute one frame. Returns Vec of f64 output values.
    pub fn execute(&mut self, input: &[f64]) -> Vec<f64> {
        let total_bars = (self.num_bars * self.channels) as usize;
        let mut output = vec![0.0f64; total_bars];
        unsafe {
            cava_execute(
                input.as_ptr() as *mut f64,
                input.len() as i32,
                output.as_mut_ptr(),
                self.plan,
            );
        }
        output
    }

    pub fn num_bars(&self) -> usize {
        self.num_bars as usize
    }

    pub fn channels(&self) -> usize {
        self.channels as usize
    }
}

impl Drop for CavaRef {
    fn drop(&mut self) {
        if !self.plan.is_null() {
            unsafe {
                cava_destroy(self.plan);
            }
        }
    }
}
