//! Shared `cpal` output stream helpers, Windows COM MTA guard, and default-device watching.
//!
//! # Audio-thread rules
//!
//! Every product using this crate renders audio in 64-frame blocks ([`RENDER_BLOCK_FRAMES`])
//! inside the `cpal` callback with no heap allocation, no locks, and no blocking I/O. Retired
//! resources (songs, synthesizers, decoded feeds) are returned to the control thread over a
//! lock-free ring buffer and dropped there.
//!
//! # Windows WASAPI workarounds
//!
//! Two Windows issues are handled here so every application gets the same behavior:
//!
//! 1. **COM apartment ([`Mta`])**: dedicated audio threads enter COM's multithreaded apartment
//!    before touching `cpal`, preventing `RPC_E_CHANGED_MODE` when reopening after a device loss.
//! 2. **Default device by id ([`default_output_device`])**: on Windows, opening `cpal`'s virtual
//!    default device registers device-notification callbacks that put Windows thread-pool threads
//!    into STA (`RustAudio/cpal#1402`). Opening the default device by its id avoids that
//!    registration; callers watch for default-device changes with [`default_id`] /
//!    [`default_moved`] or [`watch_until_stopped`].

pub mod apartment;

pub use apartment::Mta;

use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};

/// Standard synthesizer render block size in frames for audio-thread callbacks.
pub const RENDER_BLOCK_FRAMES: usize = 64;

/// How long a `cpal` stream activation may wait before giving up.
pub const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);

/// How often a stream following the system default checks whether the default device changed.
pub const DEFAULT_WATCH: Duration = Duration::from_millis(500);

/// How many times [`retry_open`] attempts to open an output device.
pub const OPEN_TRIES: u32 = 3;

/// Pause between retries in [`retry_open`].
pub const OPEN_RETRY_PAUSE: Duration = Duration::from_millis(250);

/// Reason recorded by [`watch_until_stopped`] when the system default device moves.
pub const DEFAULT_CHANGED: &str = "the default output device changed";

/// Why an audio output device or stream could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum OutputError {
    /// The system has no output device.
    #[error("no audio output device")]
    NoDevice,
    /// The device could not be queried or configured.
    #[error("audio device: {0}")]
    Device(String),
    /// The device's sample format does not carry PCM samples we can convert.
    #[error("unsupported sample format {0}")]
    SampleFormat(cpal::SampleFormat),
    /// The stream could not be created or started.
    #[error("audio stream: {0}")]
    Stream(String),
}

impl OutputError {
    /// Whether retrying shortly after this error may succeed.
    ///
    /// A missing or refusing device may be in the middle of a default-device switch; an
    /// unsupported sample format will not change on retry.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::NoDevice | Self::Device(_) | Self::Stream(_))
    }
}

/// Whether a `cpal` stream error ends the stream permanently.
///
/// `DeviceNotAvailable` means the device is gone. `StreamInvalidated` means the backend requires
/// rebuilding the stream (for example, on Windows when the default output changes). Other kinds
/// such as `Xrun` are recoverable and the backend carries on.
#[must_use]
pub fn ends_the_stream(kind: cpal::ErrorKind) -> bool {
    matches!(
        kind,
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
    )
}

/// The current default output device's identifier, if there is one.
#[must_use]
pub fn default_id(host: &cpal::Host) -> Option<String> {
    let device = host.default_output_device()?;
    device.id().ok().map(|id| id.to_string())
}

/// Whether the system default device has moved away from `stream_device`.
///
/// A temporary `None` (no default device for a moment) returns `false`: the stream itself reports
/// when its device is gone.
#[must_use]
pub fn default_moved(stream_device: &str, default_now: Option<&str>) -> bool {
    default_now.is_some_and(|now| now != stream_device)
}

/// Resolves the default output device for `host`.
///
/// On Windows, finds the default device by its id from `host.output_devices()` to avoid `cpal`'s
/// virtual default device notification bug (`RustAudio/cpal#1402`), returning `Some(id)` so the
/// caller can watch for default-device changes. Elsewhere, returns `host.default_output_device()`
/// with `None`.
pub fn default_output_device(
    host: &cpal::Host,
) -> Result<(cpal::Device, Option<String>), OutputError> {
    let default = host.default_output_device().ok_or(OutputError::NoDevice)?;
    if !cfg!(target_os = "windows") {
        return Ok((default, None));
    }
    let id = default
        .id()
        .map_err(|e| OutputError::Device(e.to_string()))?;
    let device = host
        .output_devices()
        .map_err(|e| OutputError::Device(e.to_string()))?
        .find(|device| device.id().is_ok_and(|other| other == id))
        .ok_or_else(|| OutputError::Device(format!("the default device {id} is not listed")))?;
    Ok((device, Some(id.to_string())))
}

/// Retries `open` up to [`OPEN_TRIES`] times while `is_retryable` holds, pausing
/// [`OPEN_RETRY_PAUSE`] between attempts.
pub fn retry_open<T, E: std::fmt::Display>(
    is_retryable: impl Fn(&E) -> bool,
    mut open: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    let mut tries = 1;
    loop {
        match open() {
            Err(e) if tries < OPEN_TRIES && is_retryable(&e) => {
                tracing::warn!(tries, "audio output did not open ({e}); trying again");
                tries += 1;
                std::thread::sleep(OPEN_RETRY_PAUSE);
            }
            result => return result,
        }
    }
}

/// Blocks until `stopped` disconnects (or receives), while optionally watching `device_id` every
/// [`DEFAULT_WATCH`] and recording [`DEFAULT_CHANGED`] in `failure` if the default device moves.
pub fn watch_until_stopped(
    stopped: &mpsc::Receiver<()>,
    device_id: Option<&str>,
    failure: &OnceLock<String>,
) {
    let Some(device_id) = device_id else {
        let _ = stopped.recv();
        return;
    };
    let host = cpal::default_host();
    while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(DEFAULT_WATCH) {
        if failure.get().is_some() {
            continue;
        }
        let now = default_id(&host);
        if default_moved(device_id, now.as_deref()) {
            tracing::info!(from = device_id, to = ?now, "default output device changed");
            let _ = failure.set(DEFAULT_CHANGED.to_owned());
        }
    }
}

/// Builds a `cpal::Stream` for any PCM [`cpal::SampleFormat`], converting from `f32` when needed.
///
/// For `F32`, `render` writes directly into the device buffer. For all other supported integer and
/// float formats (`I8`, `I16`, `I24`, `I32`, `I64`, `U8`, `U16`, `U24`, `U32`, `U64`, `F64`),
/// `render` writes into a pre-allocated `f32` scratch buffer and each sample is clamped to
/// `[-1.0, 1.0 - f32::EPSILON]` before conversion via [`cpal::FromSample`].
pub fn build_f32_stream<F, E>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    mut render: F,
    on_error: E,
    timeout: Option<Duration>,
) -> Result<cpal::Stream, OutputError>
where
    F: FnMut(&mut [f32], &cpal::OutputCallbackInfo) + Send + 'static,
    E: FnMut(cpal::Error) + Send + 'static,
{
    match sample_format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], info: &cpal::OutputCallbackInfo| render(data, info),
            on_error,
            timeout,
        ),
        cpal::SampleFormat::I8 => converting::<i8>(device, config, render, on_error, timeout),
        cpal::SampleFormat::I16 => converting::<i16>(device, config, render, on_error, timeout),
        cpal::SampleFormat::I24 => {
            converting::<cpal::I24>(device, config, render, on_error, timeout)
        }
        cpal::SampleFormat::I32 => converting::<i32>(device, config, render, on_error, timeout),
        cpal::SampleFormat::I64 => converting::<i64>(device, config, render, on_error, timeout),
        cpal::SampleFormat::U8 => converting::<u8>(device, config, render, on_error, timeout),
        cpal::SampleFormat::U16 => converting::<u16>(device, config, render, on_error, timeout),
        cpal::SampleFormat::U24 => {
            converting::<cpal::U24>(device, config, render, on_error, timeout)
        }
        cpal::SampleFormat::U32 => converting::<u32>(device, config, render, on_error, timeout),
        cpal::SampleFormat::U64 => converting::<u64>(device, config, render, on_error, timeout),
        cpal::SampleFormat::F64 => converting::<f64>(device, config, render, on_error, timeout),
        other => return Err(OutputError::SampleFormat(other)),
    }
    .map_err(|e| OutputError::Stream(e.to_string()))
}

fn converting<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut render: impl FnMut(&mut [f32], &cpal::OutputCallbackInfo) + Send + 'static,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
    timeout: Option<Duration>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let mut scratch: Vec<f32> = Vec::with_capacity(8192 * channels.max(1));
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            // Grows only if the device hands a larger buffer than ever before.
            scratch.resize(data.len(), 0.0);
            render(&mut scratch, info);
            for (out, sample) in data.iter_mut().zip(scratch.iter()) {
                *out = T::from_sample(sample.clamp(-1.0, 1.0 - f32::EPSILON));
            }
        },
        on_error,
        timeout,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_device_gone_or_changed_ends_the_stream() {
        assert!(ends_the_stream(cpal::ErrorKind::DeviceNotAvailable));
        assert!(
            ends_the_stream(cpal::ErrorKind::StreamInvalidated),
            "a new default device, as headphones connecting make"
        );
        assert!(
            !ends_the_stream(cpal::ErrorKind::Xrun),
            "an underrun carries on"
        );
    }

    #[test]
    fn only_another_default_device_moves_the_stream() {
        assert!(!default_moved("speakers", Some("speakers")));
        assert!(
            default_moved("speakers", Some("headphones")),
            "headphones connected"
        );
        assert!(
            !default_moved("headphones", None),
            "no default for a moment: the stream reports the device gone itself"
        );
    }

    #[test]
    fn device_errors_are_retryable_and_sample_format_errors_are_not() {
        assert!(OutputError::NoDevice.is_retryable());
        assert!(OutputError::Device("busy".into()).is_retryable());
        assert!(OutputError::Stream("invalidated".into()).is_retryable());
        assert!(!OutputError::SampleFormat(cpal::SampleFormat::DsdU8).is_retryable());
    }
}
