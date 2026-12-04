//! Updates outside an app store: the latest GitHub release, and this platform's download from it (Android APK,
//! Windows setup, Linux archive), installed over the running app. The repository is private, so the requests carry the
//! user's GitHub token (Settings > Updates) while the repository is private.

const LATEST: &str = "https://api.github.com/repos/ctmusall/PanelPeeper/releases/latest";
/// This platform's release asset (named by `.github/workflows/build.yml`).
pub const ASSET: &str = if cfg!(target_os = "android") {
    "PanelPeeper-android-arm64.apk"
} else if cfg!(windows) {
    "PanelPeeper-windows-x64-setup.exe"
} else {
    "PanelPeeper-linux-x64.tar.gz"
};

/// Where to make a GitHub token that can read the releases, and what to tick.
pub const TOKEN_URL: &str = "https://github.com/settings/personal-access-tokens/new";
pub const TOKEN_HELP: &str = "On GitHub: Settings > Developer settings > Fine-grained tokens > Generate new token. Repository access: Only select repositories > PanelPeeper. Permissions: Contents > Read-only. Copy the token and paste it here.";

fn get(url: &str, token: &str, accept: &str) -> Result<reqwest::blocking::Response, String> {
    let mut req = crate::sources::client().get(url).header(reqwest::header::ACCEPT, accept);
    if !token.trim().is_empty() {
        req = req.bearer_auth(token.trim());
    }
    match req.send().and_then(|r| r.error_for_status()) {
        Ok(r) => Ok(r),
        // A private repository is "not found" without a token that can read it.
        Err(e) if matches!(e.status().map(|s| s.as_u16()), Some(401 | 403 | 404)) => Err(if token.trim().is_empty() {
            "GitHub has no public release here: if the repository is private, add a token below".into()
        } else {
            "GitHub refused the request: check the token below".into()
        }),
        Err(e) => Err(with_causes(&e)),
    }
}

/// An error and what caused it: reqwest's own message ("error sending request") leaves out why.
fn with_causes(e: &dyn std::error::Error) -> String {
    let mut msg = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        msg = format!("{msg}: {c}");
        cause = c.source();
    }
    msg
}

/// The latest release's version, and its download URL for this platform if it is newer than this build.
pub fn check(token: &str) -> Result<(String, Option<String>), String> {
    let r = get(LATEST, token, "application/vnd.github+json")?;
    let v: serde_json::Value = serde_json::from_reader(r).map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    let version = tag.trim_start_matches('v').to_string();
    if !newer(tag, env!("CARGO_PKG_VERSION")) {
        return Ok((version, None));
    }
    // The asset's API URL: unlike its browser URL, it takes the token.
    let url = v["assets"].as_array().into_iter().flatten().find(|a| a["name"] == ASSET).and_then(|a| a["url"].as_str());
    match url {
        Some(u) => Ok((version, Some(u.to_string()))),
        None => Err(format!("release {tag} has no {ASSET}")),
    }
}

/// Downloads the release asset to `path`, reporting (bytes done, total).
pub fn download(url: &str, token: &str, path: &std::path::Path, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut r = get(url, token, "application/octet-stream")?;
    let total = r.content_length().unwrap_or(0);
    let mut f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let (mut buf, mut done) = (vec![0; 1 << 16], 0u64);
    loop {
        let n = r.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
}

/// Starts installing the downloaded asset. Ok(true): the installer runs (Windows and Linux: the app should now close,
/// and the new version starts itself). Ok(false): Android sent the user to allow installs first.
pub fn install(path: &std::path::Path) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    return crate::android::install_apk(path);
    #[cfg(windows)]
    return install_windows(path);
    #[cfg(not(any(target_os = "android", windows)))]
    return install_linux(path);
}

/// Runs the setup silently once this process has exited. It installs over the current install (all users when the app
/// is in Program Files, which asks for admin) and relaunches the app (`/RELAUNCH=1`, see installer/PanelPeeper.iss).
#[cfg(windows)]
fn install_windows(setup: &std::path::Path) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("no app folder")?;
    if !dir.join("unins000.exe").exists() {
        return Err("this copy wasn't installed with the setup: download the new version from GitHub".into());
    }
    let mut args = vec!["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/RELAUNCH=1"];
    let program_files = std::env::var_os("ProgramFiles").map(std::path::PathBuf::from);
    args.push(if program_files.is_some_and(|p| exe.starts_with(p)) { "/ALLUSERS" } else { "/CURRENTUSER" });
    // DETACHED_PROCESS: the setup outlives the app.
    std::process::Command::new(setup).args(args).creation_flags(0x0000_0008).spawn().map_err(|e| e.to_string())?;
    Ok(true)
}

/// Unpacks the archive and runs its install.sh, which replaces the per-user install the app runs from, then starts the
/// new binary; the app closes itself after this returns.
#[cfg(not(any(target_os = "android", windows)))]
fn install_linux(archive: &std::path::Path) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if exe.parent().and_then(|d| d.file_name()).is_none_or(|n| n != "panelpeeper-app") {
        return Err("this copy wasn't installed with install.sh: download the new version from GitHub".into());
    }
    let dir = archive.with_extension("").with_extension("");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let run = |cmd: &mut std::process::Command| -> Result<(), String> {
        let out = cmd.output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    };
    run(std::process::Command::new("tar").arg("-xzf").arg(archive).arg("-C").arg(&dir))?;
    run(&mut std::process::Command::new(dir.join("PanelPeeper/install.sh")))?;
    std::process::Command::new(&exe).spawn().map_err(|e| e.to_string())?;
    Ok(true)
}

/// Whether version tag `a` ("v0.8.10") is newer than `b` ("0.8.9").
fn newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| s.trim_start_matches('v').split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    parse(a) > parse(b)
}

#[cfg(test)]
mod tests {
    #[test]
    fn newer_compares_numerically() {
        assert!(super::newer("v0.8.10", "0.8.9"));
        assert!(super::newer("v1.0.0", "0.9.9"));
        assert!(!super::newer("v0.8.1", "0.8.1"));
        assert!(!super::newer("v0.8.0", "0.8.1"));
        assert!(!super::newer("", "0.8.1"));
    }
}
