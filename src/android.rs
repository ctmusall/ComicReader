//! Android glue: the app's data folder, "All files access" for the shared Comics folder, and TLS root certificates.

use jni::objects::JObject;
use jni::{JNIEnv, JavaVM};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use winit::platform::android::activity::AndroidApp;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
static APP: OnceLock<AndroidApp> = OnceLock::new();

/// Sends `log` output (ours, eframe's, wgpu's) and panics to logcat under the tag "PanelPeeper".
pub fn init_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("PanelPeeper"),
    );
    std::panic::set_hook(Box::new(|info| {
        log::error!(
            "{info}
{}",
            std::backtrace::Backtrace::force_capture()
        )
    }));
}

pub fn init(app: &AndroidApp) {
    if let Some(p) = app.internal_data_path() {
        let _ = DATA_DIR.set(p);
    }
    let _ = APP.set(app.clone());
}

/// winit does not raise the soft keyboard on Android: show it while a text field has focus, hide it after.
/// The keyboard closed some other way (Back, its own hide key): the field gives up focus too, so tapping a field brings
/// the keyboard back.
pub fn sync_keyboard(ctx: &egui::Context) {
    static SHOWN: AtomicBool = AtomicBool::new(false);
    static UP: AtomicBool = AtomicBool::new(false);
    // Taller than any navigation bar: the keyboard is up.
    let up = insets()[3] / ctx.pixels_per_point() > 150.0;
    if UP.swap(up, Ordering::Relaxed) && !up && SHOWN.load(Ordering::Relaxed) {
        ctx.memory_mut(|m| m.stop_text_input());
        SHOWN.store(false, Ordering::Relaxed);
    }
    let want = ctx.egui_wants_keyboard_input();
    if want != SHOWN.swap(want, Ordering::Relaxed)
        && let Some(app) = APP.get()
    {
        if want { app.show_soft_input(true) } else { app.hide_soft_input(true) }
    }
}

/// End of each frame: drop egui's text-input request; `sync_keyboard` opens and closes the keyboard from focus alone.
/// The integration would act on it by turning the keyboard off and on: when a tap moves the cursor ("interrupt
/// composition"), and on frames where the focused field is out of view (the opening keyboard covers it). Each of those
/// closed and reopened the keyboard. On Android the request carries nothing else (no cursor area, no purpose).
pub fn drop_ime(ctx: &egui::Context) {
    ctx.output_mut(|o| o.ime = None);
}

pub fn data_dir() -> Option<PathBuf> {
    DATA_DIR.get().cloned()
}

/// Runs `f` with a JNI env and the activity. A Java exception is cleared and returned as an error.
fn with_activity<T>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Result<T, String> {
    // ndk_context's context is the Application, which has no window and can't start activities without
    // FLAG_ACTIVITY_NEW_TASK: use the NativeActivity itself.
    let app = APP.get().ok_or("Android app not initialized")?;
    // SAFETY: both pointers are valid global references held by android-activity for the life of the process.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    let r = f(&mut env, &activity);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe(); // stack trace to logcat (System.err); also clears it
        let _ = env.exception_clear();
    }
    r.map_err(|e| e.to_string())
}

/// Whether the user has granted "All files access" (MANAGE_EXTERNAL_STORAGE, Android 11+).
pub fn has_storage_access() -> bool {
    with_activity(|env, _| env.call_static_method("android/os/Environment", "isExternalStorageManager", "()Z", &[])?.z()).unwrap_or(false)
}

/// Opens the system page where the user grants "All files access" to this app.
pub fn request_storage_access() -> Result<(), String> {
    with_activity(|env, activity| {
        let pkg = env.call_method(activity, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
        let prefix = env.new_string("package:")?;
        let uri = env.call_method(&prefix, "concat", "(Ljava/lang/String;)Ljava/lang/String;", &[(&pkg).into()])?.l()?;
        let uri = env.call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[(&uri).into()])?.l()?;
        let action = env.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
        let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V", &[(&action).into(), (&uri).into()])?;
        env.call_method(activity, "startActivity", "(Landroid/content/Intent;)V", &[(&intent).into()])?;
        Ok(())
    })
}

/// The system CA store. reqwest's default verifier on Android needs a Kotlin helper library; reading the
/// store directly avoids that. Android 14+ keeps it in the Conscrypt APEX.
pub fn root_certs() -> Vec<reqwest::Certificate> {
    ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"]
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|pem| reqwest::Certificate::from_pem(&pem).ok())
        .collect()
}

/// Back from the library: send the app to the background like other Android apps, keeping its state.
pub fn move_to_back() {
    if let Err(e) = with_activity(|env, activity| {
        env.call_method(activity, "moveTaskToBack", "(Z)Z", &[true.into()])
            .map(|_| ())
    }) {
        log::warn!("moveTaskToBack: {e}");
    }
}

/// Space taken by the status bar, navigation bar, display cutout and soft keyboard, in physical pixels:
/// [left, top, right, bottom]. NativeActivity draws under all of them.
pub fn insets() -> [f32; 4] {
    with_activity(|env, activity| {
        let window = env
            .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        let decor = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        let wi = env
            .call_method(
                &decor,
                "getRootWindowInsets",
                "()Landroid/view/WindowInsets;",
                &[],
            )?
            .l()?;
        if wi.is_null() {
            return Ok([0.0; 4]);
        }
        let ty = |env: &mut JNIEnv, name: &str| {
            env.call_static_method("android/view/WindowInsets$Type", name, "()I", &[])?
                .i()
        };
        let mask = ty(env, "systemBars")? | ty(env, "displayCutout")? | ty(env, "ime")?;
        let ins = env
            .call_method(
                &wi,
                "getInsets",
                "(I)Landroid/graphics/Insets;",
                &[mask.into()],
            )?
            .l()?;
        let mut side = |f: &str| {
            env.get_field(&ins, f, "I")
                .and_then(|v| v.i())
                .map(|v| v as f32)
        };
        Ok([side("left")?, side("top")?, side("right")?, side("bottom")?])
    })
    .unwrap_or_else(|e| {
        static LOGGED: AtomicBool = AtomicBool::new(false);
        if !LOGGED.swap(true, Ordering::Relaxed) {
            log::error!("window insets: {e}");
        }
        [0.0; 4]
    })
}

/// Keeps the screen on while reading. Window flags are out of reach (android-activity's set_window_flags
/// deadlocks against the running event loop), so this holds a screen wake lock instead. Acts on changes only.
pub fn set_reading(reading: bool) {
    static READING: AtomicBool = AtomicBool::new(false);
    static LOCK: std::sync::Mutex<Option<jni::objects::GlobalRef>> = std::sync::Mutex::new(None);
    if READING.swap(reading, Ordering::Relaxed) == reading {
        return;
    }
    let r = with_activity(|env, activity| {
        let mut held = LOCK.lock().unwrap();
        if held.is_none() {
            let name = env.new_string("power")?;
            let pm = env
                .call_method(
                    activity,
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[(&name).into()],
                )?
                .l()?;
            let tag = env.new_string("PanelPeeper:reading")?;
            // SCREEN_BRIGHT_WAKE_LOCK | ON_AFTER_RELEASE
            let lock = env
                .call_method(
                    &pm,
                    "newWakeLock",
                    "(ILjava/lang/String;)Landroid/os/PowerManager$WakeLock;",
                    &[(0x0a | 0x2000_0000).into(), (&tag).into()],
                )?
                .l()?;
            env.call_method(&lock, "setReferenceCounted", "(Z)V", &[false.into()])?;
            *held = Some(env.new_global_ref(lock)?);
        }
        let lock = held.as_ref().unwrap();
        if reading {
            env.call_method(lock, "acquire", "()V", &[])?;
        } else {
            env.call_method(lock, "release", "()V", &[])?;
        }
        Ok(())
    });
    if let Err(e) = r {
        log::warn!("screen wake lock: {e}");
    }
}

/// Starts DownloadService (a foreground service with a notification) while downloads run, so Android doesn't
/// freeze or end the process when the app goes to the background; stops it when the queue is empty. Acts on changes only.
pub fn set_downloading(on: bool) {
    static ON: AtomicBool = AtomicBool::new(false);
    if ON.swap(on, Ordering::Relaxed) == on {
        return;
    }
    let r = with_activity(|env, activity| {
        if on {
            request_notifications(env, activity)?;
        }
        let intent = service_intent(env, activity)?;
        if on {
            env.call_method(activity, "startForegroundService", "(Landroid/content/Intent;)Landroid/content/ComponentName;", &[(&intent).into()])?;
        } else {
            env.call_method(activity, "stopService", "(Landroid/content/Intent;)Z", &[(&intent).into()])?;
        }
        Ok(())
    });
    if let Err(e) = r {
        log::warn!("download service: {e}");
    }
}

fn service_intent<'l>(env: &mut JNIEnv<'l>, activity: &JObject) -> jni::errors::Result<JObject<'l>> {
    let pkg = env.call_method(activity, "getPackageName", "()Ljava/lang/String;", &[])?.l()?;
    let class = env.new_string("io.github.ctmusall.comicreader.DownloadService")?;
    let intent = env.new_object("android/content/Intent", "()V", &[])?;
    env.call_method(&intent, "setClassName", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;", &[(&pkg).into(), (&class).into()])?;
    Ok(intent)
}

/// The download notification shows the current issue, its progress and how many are active. Called from the
/// downloader thread on every progress tick; updates the notification when the issue, the count or the percent
/// (in steps of 5) changes.
pub fn download_progress(title: &str, done: usize, total: usize, left: usize) {
    static LAST: std::sync::Mutex<(String, i32, usize)> = std::sync::Mutex::new((String::new(), -2, 0));
    let pct = if total > 0 { (done * 100 / total) as i32 / 5 * 5 } else { -1 };
    {
        let mut last = LAST.lock().unwrap();
        if last.0 == title && last.1 == pct && last.2 == left {
            return;
        }
        *last = (title.to_string(), pct, left);
    }
    let r = with_activity(|env, activity| {
        let intent = service_intent(env, activity)?;
        let put = "(Ljava/lang/String;I)Landroid/content/Intent;";
        let (k, v) = (env.new_string("title")?, env.new_string(title)?);
        env.call_method(&intent, "putExtra", "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;", &[(&k).into(), (&v).into()])?;
        let k = env.new_string("progress")?;
        env.call_method(&intent, "putExtra", put, &[(&k).into(), pct.into()])?;
        let k = env.new_string("active")?;
        env.call_method(&intent, "putExtra", put, &[(&k).into(), (left as i32 + 1).into()])?;
        env.call_method(activity, "startForegroundService", "(Landroid/content/Intent;)Landroid/content/ComponentName;", &[(&intent).into()])?;
        Ok(())
    });
    if let Err(e) = r {
        log::warn!("download notification: {e}");
    }
}

/// Android 13+ hides the download notification unless the user allows notifications; asks once per run.
fn request_notifications(env: &mut JNIEnv, activity: &JObject) -> jni::errors::Result<()> {
    static ASKED: AtomicBool = AtomicBool::new(false);
    let sdk = env.get_static_field("android/os/Build$VERSION", "SDK_INT", "I")?.i()?;
    if sdk < 33 || ASKED.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    let perm = env.new_string("android.permission.POST_NOTIFICATIONS")?;
    let granted = env.call_method(activity, "checkSelfPermission", "(Ljava/lang/String;)I", &[(&perm).into()])?.i()? == 0;
    if !granted {
        let perms = env.new_object_array(1, "java/lang/String", &perm)?;
        env.call_method(activity, "requestPermissions", "([Ljava/lang/String;I)V", &[(&perms).into(), 1.into()])?;
    }
    Ok(())
}
