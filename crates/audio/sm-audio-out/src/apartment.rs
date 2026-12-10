//! COM's multithreaded apartment, for threads that talk to WASAPI on Windows.
//!
//! `cpal` joins the thread it first touches to COM's single-threaded apartment (STA), which is
//! meant for threads that pump window messages. Audio threads never do. When a device disappears
//! (for example Bluetooth headphones disconnecting) and the output is opened again on another
//! device, activating the new audio client on an STA thread fails with `RPC_E_CHANGED_MODE`.
//! Joining the multithreaded apartment (MTA) first avoids this: `cpal` keeps a thread already in
//! the MTA as it is.
//!
//! [`Mta`] is a no-op off Windows, so callers can hold one unconditionally without a `cfg`.

#[cfg(target_os = "windows")]
#[path = "apartment/windows.rs"]
mod platform;

#[cfg(not(target_os = "windows"))]
#[path = "apartment/other.rs"]
mod platform;

/// Holds the calling thread in COM's multithreaded apartment while it lives.
///
/// A thread already in the single-threaded apartment stays there, and the guard leaves nothing on
/// drop: it pairs only its own `CoInitializeEx` call.
///
/// Not `Send`: a COM apartment belongs to a thread, and leaving it from another is undefined.
#[derive(Debug)]
pub struct Mta {
    joined: bool,
    refused: bool,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Mta {
    /// Joins the calling thread to COM's multithreaded apartment on Windows; a no-op elsewhere.
    #[must_use]
    pub fn enter() -> Self {
        let joined = platform::initialize();
        let refused = cfg!(target_os = "windows") && !joined;
        Self {
            joined,
            refused,
            _not_send: std::marker::PhantomData,
        }
    }

    /// Whether the thread was already in the single-threaded apartment and stayed there.
    ///
    /// Always `false` off Windows. Not an error on a foreign thread pool, but worth logging on a
    /// dedicated audio thread.
    #[must_use]
    pub fn refused(&self) -> bool {
        self.refused
    }
}

impl Drop for Mta {
    fn drop(&mut self) {
        if self.joined {
            platform::uninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_thread_joins_and_a_nested_guard_does_too() {
        std::thread::spawn(|| {
            let outer = Mta::enter();
            let inner = Mta::enter();
            assert!(!outer.refused());
            assert!(!inner.refused());
        })
        .join()
        .expect("the thread ran");
    }
}
