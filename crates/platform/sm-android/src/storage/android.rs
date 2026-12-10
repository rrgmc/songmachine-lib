//! Android implementation of internal and external storage queries via JNI.

use std::path::PathBuf;

use super::ExternalStorage;

/// Returns the app's private storage directory (`Context.getFilesDir().getAbsolutePath()`).
#[must_use]
pub fn internal_dir() -> Option<PathBuf> {
    match query_internal() {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(%error, "could not query Android internal storage directory");
            None
        }
    }
}

/// Returns the app's public per-app files directory (`Context.getExternalFilesDir(null)`) and
/// whether external storage is currently mounted read-write (`"mounted"`).
#[must_use]
pub fn external_dir() -> Option<ExternalStorage> {
    match query_external() {
        Ok(storage) => storage,
        Err(error) => {
            tracing::warn!(%error, "could not query Android external storage directory");
            None
        }
    }
}

#[expect(
    unsafe_code,
    reason = "rebuilding jni handles from the raw pointers publish stored; both are null-checked"
)]
fn with_activity<T>(
    f: impl FnOnce(&mut jni::Env<'_>, &jni::objects::JObject<'_>) -> Result<T, jni::errors::Error>,
) -> Result<T, String> {
    let context = ndk_context::android_context();
    let raw_vm = context.vm();
    let raw_activity = context.context();
    if raw_vm.is_null() || raw_activity.is_null() {
        return Err("the Android context was never published".to_owned());
    }
    // SAFETY: the loader's VM pointer, which outlives the process's use of it.
    let vm = unsafe { jni::JavaVM::from_raw(raw_vm.cast()) };
    vm.attach_current_thread(|env: &mut jni::Env<'_>| {
        // SAFETY: the global reference `publish` created and never releases.
        let activity = unsafe { jni::objects::JObject::from_raw(env, raw_activity.cast()) };
        f(env, &activity)
    })
    .map_err(|error: jni::errors::Error| error.to_string())
}

fn file_absolute_path(
    env: &mut jni::Env<'_>,
    file: jni::objects::JObject<'_>,
) -> Result<Option<PathBuf>, jni::errors::Error> {
    if file.is_null() {
        return Ok(None);
    }
    let path_obj = env
        .call_method(
            &file,
            jni::jni_str!("getAbsolutePath"),
            jni::jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    if path_obj.is_null() {
        return Ok(None);
    }
    let jstr = env.cast_local::<jni::objects::JString>(path_obj)?;
    let path = jstr.try_to_string(env)?;
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}

fn query_internal() -> Result<Option<PathBuf>, String> {
    with_activity(|env, activity| {
        let file = env
            .call_method(
                activity,
                jni::jni_str!("getFilesDir"),
                jni::jni_sig!("()Ljava/io/File;"),
                &[],
            )?
            .l()?;
        file_absolute_path(env, file)
    })
}

fn query_external() -> Result<Option<ExternalStorage>, String> {
    with_activity(|env, activity| {
        let state_obj = env
            .call_static_method(
                jni::jni_str!("android/os/Environment"),
                jni::jni_str!("getExternalStorageState"),
                jni::jni_sig!("()Ljava/lang/String;"),
                &[],
            )?
            .l()?;
        let state = if state_obj.is_null() {
            String::new()
        } else {
            env.cast_local::<jni::objects::JString>(state_obj)?
                .try_to_string(env)?
        };
        let writable = state == "mounted";
        let readable = writable || state == "mounted_ro";
        tracing::info!(%state, writable, "android external storage state");
        if !readable {
            return Ok(None);
        }

        let null_type = jni::objects::JObject::null();
        let file = env
            .call_method(
                activity,
                jni::jni_str!("getExternalFilesDir"),
                jni::jni_sig!("(Ljava/lang/String;)Ljava/io/File;"),
                &[jni::objects::JValue::Object(&null_type)],
            )?
            .l()?;
        Ok(file_absolute_path(env, file)?.map(|path| ExternalStorage { path, writable }))
    })
}
