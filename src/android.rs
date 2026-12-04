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

/// The focused egui text field as mirrored into the hidden Android field (`TextBridge.java`), which the soft keyboard
/// types into. Text and selection are in chars, as egui counts them.
#[derive(Default)]
struct Bridge {
    /// The hidden field is focused with the keyboard up (else `raw`, or nothing).
    shown: bool,
    /// A field that does not report its text (a password): the keyboard sends raw key events as before.
    raw: bool,
    /// Frames the focused field went without reporting its text.
    missed: u8,
    focus: Option<egui::Id>,
    /// What the hidden field holds.
    mirror: (String, usize, usize),
    /// Selection to put on the egui field once this frame's edit is applied.
    pending: Option<(usize, usize)>,
}

static BRIDGE: std::sync::Mutex<Option<Bridge>> = std::sync::Mutex::new(None);

/// Start of each frame: open or close the keyboard with text focus, and apply what was typed into the hidden field to
/// the focused egui field as egui input (replace the changed span, then Enter if pressed).
/// The keyboard closed some other way (Back, its own hide key): the field gives up focus too, so tapping a field brings
/// the keyboard back.
pub fn sync_keyboard(ctx: &egui::Context) {
    static UP: AtomicBool = AtomicBool::new(false);
    static AWAY: AtomicBool = AtomicBool::new(false);
    let mut guard = BRIDGE.lock().unwrap();
    let b = guard.get_or_insert_with(Bridge::default);
    // Taller than any navigation bar: the keyboard is up.
    let up = insets()[3] / ctx.pixels_per_point() > 150.0;
    let was_up = UP.swap(up, Ordering::Relaxed);
    // A system window has focus (the keyboard picker from a long-pressed space bar): the keyboard hides for it, but
    // closing the field here would dismiss the picker. On return, raise the keyboard again (maybe a new one).
    let away = ctx.input(|i| i.viewport().focused) == Some(false);
    if away {
        AWAY.store(true, Ordering::Relaxed);
        return;
    }
    if AWAY.swap(false, Ordering::Relaxed) {
        if !up && b.shown {
            b.shown = false;
        }
        return;
    }
    if was_up && !up && (b.shown || b.raw) {
        ctx.memory_mut(|m| m.stop_text_input());
        close(b);
        return;
    }
    // The long-press menu's choice, from the last frame.
    let action = ctx.data_mut(|d| {
        let a = d.get_temp::<(egui::Id, crate::widgets::MenuAction)>(crate::widgets::menu_action_id());
        d.remove::<(egui::Id, crate::widgets::MenuAction)>(crate::widgets::menu_action_id());
        a
    });
    if let Some((id, a)) = action {
        // Tapping the menu button took focus off the field: give it back so the field takes the event.
        ctx.memory_mut(|m| m.request_focus(id));
        use crate::widgets::MenuAction;
        let ev = match a {
            MenuAction::Cut => Some(egui::Event::Cut),
            MenuAction::Copy => Some(egui::Event::Copy),
            MenuAction::Paste => clipboard().filter(|t| !t.is_empty()).map(egui::Event::Paste),
            MenuAction::SelectAll => {
                if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
                    use egui::text::{CCursor, CCursorRange};
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(b.mirror.0.chars().count()))));
                    state.store(ctx, id);
                }
                None
            }
        };
        if let Some(ev) = ev {
            ctx.input_mut(|i| i.events.push(ev));
        }
    }
    let (Some(id), true) = (ctx.memory(|m| m.focused()), b.shown) else { return };
    if b.focus != Some(id) {
        return;
    }
    let Some(polled) = bridge_call(|env, class, _| {
        let s = env.call_static_method(class, "poll", "()Ljava/lang/String;", &[])?.l()?;
        if s.is_null() {
            return Ok(None);
        }
        let s = jni::objects::JString::from(s);
        Ok(Some(String::from(env.get_string(&s)?)))
    })
    .ok()
    .flatten() else {
        return;
    };
    let mut parts = polled.splitn(4, ',');
    let (Some(s), Some(e), Some(enter), Some(text)) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return };
    let (s, e) = (s.parse().unwrap_or(0), e.parse().unwrap_or(0));
    if text != b.mirror.0 {
        let (from, to, insert) = crate::widgets::changed_span(&b.mirror.0, text);
        if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
            use egui::text::{CCursor, CCursorRange};
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))));
            state.store(ctx, id);
            let ev = if insert.is_empty() {
                egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
            } else {
                egui::Event::Paste(insert)
            };
            ctx.input_mut(|i| i.events.push(ev));
        }
    }
    b.mirror = (text.to_string(), s, e);
    b.pending = Some((s.min(e), s.max(e)));
    if enter == "1" {
        ctx.input_mut(|i| i.events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }));
    }
}

fn close(b: &mut Bridge) {
    if b.shown {
        let _ = bridge_call(|env, class, activity| {
            env.call_static_method(class, "hide", "(Landroid/app/Activity;)V", &[activity.into()]).map(|_| ())
        });
    }
    if b.raw && let Some(app) = APP.get() {
        app.hide_soft_input(true);
    }
    *b = Bridge::default();
}

/// End of each frame: track the focused text field and keep the hidden field in step with it.
///
/// Also drops egui's text-input request: the integration would act on it by turning the keyboard off and on when a tap
/// moves the cursor ("interrupt composition") and on frames where the focused field is out of view (the opening
/// keyboard covers it), closing and reopening the keyboard each time.
pub fn end_frame(ctx: &egui::Context) {
    ctx.output_mut(|o| o.ime = None);
    // No field focused (navigated away with its menu open): drop the menu and egui's usual focus rule.
    if ctx.memory(|m| m.focused()).is_none() {
        ctx.data_mut(|d| d.remove::<egui::Id>(crate::widgets::menu_id()));
        ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Clicks);
    }
    // egui's Copy and Cut (menu or hardware keys) go to the Android clipboard; the integration has none here.
    let copied: Vec<String> = ctx.output_mut(|o| {
        let mut out = Vec::new();
        o.commands.retain(|c| match c {
            egui::OutputCommand::CopyText(t) => {
                out.push(t.clone());
                false
            }
            _ => true,
        });
        out
    });
    if let Some(t) = copied.last() {
        set_clipboard(t);
    }
    let mut guard = BRIDGE.lock().unwrap();
    let b = guard.get_or_insert_with(Bridge::default);
    let focus = ctx.memory(|m| m.focused()).filter(|_| ctx.egui_wants_keyboard_input());
    let Some(id) = focus else {
        if b.shown || b.raw {
            close(b);
        }
        return;
    };
    if b.focus != Some(id) {
        close(b);
        b.focus = Some(id);
    }
    if b.raw {
        return;
    }
    // The field reports its text through `widgets::typed`; one that doesn't gets raw key input as before.
    let typed = ctx.data_mut(|d| {
        let t = d.get_temp::<crate::widgets::Typed>(crate::widgets::typed_id());
        d.remove::<crate::widgets::Typed>(crate::widgets::typed_id());
        t
    });
    let Some(crate::widgets::Typed { text, kind, .. }) = typed.filter(|t| t.id == id) else {
        // A field focused this frame reports from the next one on.
        b.missed += 1;
        if b.missed < 2 {
            return;
        }
        close(b);
        b.focus = Some(id);
        b.raw = true;
        if let Some(app) = APP.get() {
            app.show_soft_input(true);
        }
        return;
    };
    let Some(mut state) = egui::TextEdit::load_state(ctx, id) else { return };
    if let Some((s, e)) = b.pending.take() {
        use egui::text::{CCursor, CCursorRange};
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(s), CCursor::new(e))));
        state.clone().store(ctx, id);
    }
    let (s, e) = state.cursor.char_range().map_or((0, 0), |r| {
        let r = r.as_sorted_char_range();
        (r.start.0, r.end.0)
    });
    // The hidden field changes without waking egui: look again soon while the keyboard is up.
    ctx.request_repaint_after(std::time::Duration::from_millis(30));
    if b.shown && b.mirror == (text.clone(), s, e) {
        return;
    }
    let r = bridge_call(|env, class, activity| {
        let t = env.new_string(&text)?;
        let args = [activity.into(), (&t).into(), (s as i32).into(), (e as i32).into()];
        if b.shown {
            env.call_static_method(class, "update", "(Landroid/app/Activity;Ljava/lang/String;II)V", &args)
        } else {
            env.call_static_method(class, "show", "(Landroid/app/Activity;Ljava/lang/String;III)V", &[args[0], args[1], args[2], args[3], (kind as i32).into()])
        }
        .map(|_| ())
    });
    match r {
        Ok(()) => {
            b.shown = true;
            b.mirror = (text, s, e);
        }
        Err(err) => log::warn!("text bridge: {err}"),
    }
}

/// The Android clipboard's text, if any.
fn clipboard() -> Option<String> {
    bridge_call(|env, class, activity| {
        let s = env.call_static_method(class, "clip", "(Landroid/app/Activity;)Ljava/lang/String;", &[activity.into()])?.l()?;
        if s.is_null() {
            return Ok(None);
        }
        let s = jni::objects::JString::from(s);
        Ok(Some(String::from(env.get_string(&s)?)))
    })
    .ok()
    .flatten()
}

fn set_clipboard(text: &str) {
    if let Err(e) = bridge_call(|env, class, activity| {
        let t = env.new_string(text)?;
        env.call_static_method(class, "setClip", "(Landroid/app/Activity;Ljava/lang/String;)V", &[activity.into(), (&t).into()]).map(|_| ())
    }) {
        log::warn!("clipboard: {e}");
    }
}

/// Runs `f` with `TextBridge`, loaded through the app's class loader (FindClass from a native thread sees only system
/// classes).
fn bridge_call<T>(f: impl FnOnce(&mut JNIEnv, &jni::objects::JClass, &JObject) -> jni::errors::Result<T>) -> Result<T, String> {
    class_call("TextBridge", f)
}

/// Runs `f` with one of the app's own Java classes, by simple name.
fn class_call<T>(class: &str, f: impl FnOnce(&mut JNIEnv, &jni::objects::JClass, &JObject) -> jni::errors::Result<T>) -> Result<T, String> {
    with_activity(|env, activity| {
        let loader = env.call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
        let name = env.new_string(format!("io.github.ctmusall.comicreader.{class}"))?;
        let class = env.call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[(&name).into()])?.l()?;
        f(env, &jni::objects::JClass::from(class), activity)
    })
}

/// Hands a downloaded APK to Android's installer (`Updater.java`). Ok(false): the user was sent to allow installs first.
pub fn install_apk(path: &std::path::Path) -> Result<bool, String> {
    class_call("Updater", |env, class, activity| {
        let p = env.new_string(path.to_string_lossy())?;
        env.call_static_method(class, "install", "(Landroid/app/Activity;Ljava/lang/String;)Z", &[activity.into(), (&p).into()])?.z()
    })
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
