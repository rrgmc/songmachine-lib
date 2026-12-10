//! Android implementation of JNI context publishing and Activity calls.

use std::ffi::c_void;
use std::sync::atomic::Ordering;

use super::JAVA_VM;

/// Publishes the `JavaVM` (from [`super::on_load`]) and the Activity returned by `get_activity` to
/// `ndk-context`, at most once.
///
/// `get_activity` is expected to return a local JNI reference to the `Activity` (for example from
/// `SDL_GetAndroidActivity()`); it is promoted to a never-released global reference. Errors are
/// logged rather than returned so an app can still start even if audio/MIDI will be unavailable.
pub fn publish(get_activity: impl FnOnce() -> *mut c_void) {
    // `ndk_context::initialize_android_context` asserts nothing was set before, so a second call
    // would abort the process.
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| match collect(get_activity) {
        Ok(()) => tracing::debug!("published the JavaVM and Activity for cpal and midir"),
        Err(error) => tracing::error!(
            %error,
            "could not publish the Android context; there will be no sound and no MIDI"
        ),
    });
}

/// Calls a no-argument `boolean` method named `method` on the published `Activity`, from any
/// thread.
///
/// Calls the method on the `Activity` object rather than looking up a class via `FindClass`, so it
/// works from threads the JVM did not start (where `FindClass` only sees the system class loader).
#[expect(
    unsafe_code,
    reason = "rebuilding jni handles from the raw pointers publish stored; both are null-checked"
)]
pub fn call_activity_bool(method: &str) -> Result<bool, String> {
    let context = ndk_context::android_context();
    let raw_vm = context.vm();
    let raw_activity = context.context();
    if raw_vm.is_null() || raw_activity.is_null() {
        return Err("the Android context was never published".to_owned());
    }
    let method_name = jni::strings::JNIString::from(method);
    // SAFETY: the loader's VM pointer, which outlives the process's use of it.
    let vm = unsafe { jni::JavaVM::from_raw(raw_vm.cast()) };
    vm.attach_current_thread(|env: &mut jni::Env<'_>| {
        // SAFETY: the global reference `publish` created and never releases.
        let activity = unsafe { jni::objects::JObject::from_raw(env, raw_activity.cast()) };
        env.call_method(&activity, &method_name, jni::jni_sig!("()Z"), &[])?
            .z()
    })
    .map_err(|error: jni::errors::Error| error.to_string())
}

/// Reads a `jstring` passed to a JNI native method into an owned Rust `String`.
///
/// Catches any panic inside the JNI call so nothing unwinds across the JNI boundary.
///
/// # Safety
///
/// `env` must be the `JNIEnv*` the JVM passed to the native method, and `string` must be a valid
/// `jstring` argument (or null) for the duration of the call.
#[expect(
    unsafe_code,
    reason = "rebuilding the JNIEnv and jstring that the JVM passed to a native method"
)]
pub unsafe fn read_jstring(env: *mut c_void, string: *mut c_void) -> Result<String, String> {
    if env.is_null() || string.is_null() {
        return Err("null JNI environment or string".to_owned());
    }
    // SAFETY: the JVM's own environment pointer for this call, as the caller promises.
    let mut unowned = unsafe { jni::EnvUnowned::from_raw(env.cast()) };
    let outcome = unowned
        .with_env(|env| -> Result<String, jni::errors::Error> {
            // SAFETY: the `jstring` argument of this native call, as the caller promises.
            let jstr = unsafe { jni::objects::JString::from_raw(env, string.cast()) };
            jstr.try_to_string(env)
        })
        .into_outcome();
    match outcome {
        jni::Outcome::Ok(text) => Ok(text),
        jni::Outcome::Err(error) => Err(error.to_string()),
        jni::Outcome::Panic(_) => Err("reading a JNI string panicked".to_owned()),
    }
}

#[expect(
    unsafe_code,
    reason = "rebuilding jni handles from raw pointers the loader and caller gave, and handing \
              them to ndk-context; both are null-checked first"
)]
fn collect(get_activity: impl FnOnce() -> *mut c_void) -> Result<(), String> {
    let raw_vm = JAVA_VM.load(Ordering::Acquire);
    if raw_vm.is_null() {
        return Err("JNI_OnLoad was never called, so there is no JavaVM".to_owned());
    }
    // SAFETY: the loader gave this pointer, and the VM outlives every use the process makes.
    let vm = unsafe { jni::JavaVM::from_raw(raw_vm.cast()) };

    let activity = get_activity();
    if activity.is_null() {
        return Err("no Android Activity was returned".to_owned());
    }

    let context = vm
        .attach_current_thread(|env: &mut jni::Env<'_>| {
            // SAFETY: a non-null local reference alive for this frame.
            let local = unsafe { jni::objects::JObject::from_raw(env, activity.cast()) };
            // `into_raw` hands out the pointer without deleting the reference: dropping `Global`
            // would call `DeleteGlobalRef` and leave `ndk-context` with a dangling pointer.
            // Deliberately never released: cpal and midir use it for the life of the process.
            env.new_global_ref(&local).map(jni::refs::Global::into_raw)
        })
        .map_err(|error: jni::errors::Error| error.to_string())?;

    // SAFETY: `raw_vm` is the loader's VM pointer and `context` is a global reference never
    // deleted. `publish`'s `Once` keeps the assertion inside from firing.
    unsafe {
        ndk_context::initialize_android_context(raw_vm, context.cast());
    }
    Ok(())
}
