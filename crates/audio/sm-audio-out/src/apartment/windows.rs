//! Windows: joining COM's multithreaded apartment on the calling thread.

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

/// Joins the calling thread to COM's multithreaded apartment.
#[expect(
    unsafe_code,
    reason = "CoInitializeEx has no safe wrapper and must run on the calling thread"
)]
pub(super) fn initialize() -> bool {
    // SAFETY: takes no pointer this code owns. A thread already in the other apartment answers
    // RPC_E_CHANGED_MODE, and one already in this one answers S_FALSE (which is still a success
    // and still requires a matching CoUninitialize); the caller records the outcome so it pairs
    // only its own call.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok()
}

/// Leaves COM's multithreaded apartment on the calling thread.
#[expect(
    unsafe_code,
    reason = "CoUninitialize balances the CoInitializeEx above and has no safe wrapper"
)]
pub(super) fn uninitialize() {
    // SAFETY: called only when `initialize` succeeded, on the same thread (the guard is `!Send`),
    // after every COM object created on that thread has been dropped.
    unsafe { CoUninitialize() };
}
