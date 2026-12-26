//! The allocator keeps large freed blocks for reuse, and they count against the
//! app's footprint. Ask for them back once a burst of work is over.

use gpui::App;
use std::{ffi::c_void, time::Duration};

unsafe extern "C" {
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

/// Release freed memory off the main thread, after `delay` lets drops finish.
pub fn release_after(delay: Duration, cx: &mut App) {
    let timer = cx.background_executor().timer(delay);
    cx.background_executor()
        .spawn(async move {
            timer.await;
            // SAFETY: a null zone means every zone, and a zero goal as much as
            // possible. The call is thread safe.
            unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
        })
        .detach();
}
