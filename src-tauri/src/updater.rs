//! Keeps Clawd up to date on macOS.
//!
//! A manifest at `update.url` (see clawd.config.json) names the newest version.
//! New versions are unpacked next to each other in Application Support and
//! never overwrite the installed app; whichever copy starts hands over to the
//! newest one. A version that fails to stay running is not started again.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Manifest {
    pub version: String,
    /// File name of the zipped app, next to the manifest
    pub file: String,
    pub sha256: String,
}

type Version = (u32, u32, u32);

pub fn parse_version(s: &str) -> Option<Version> {
    let mut parts = s.split('.').map(|p| p.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Where to download the app from. The file has to sit beside the manifest,
/// so a manifest cannot point anywhere else.
pub fn download_url(manifest_url: &str, file: &str) -> Option<String> {
    let safe = file.ends_with(".zip")
        && !file.starts_with('.')
        && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    let (folder, _) = manifest_url.rsplit_once('/')?;
    (safe && manifest_url.starts_with("https://")).then(|| format!("{folder}/{file}"))
}

#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::thread::sleep;
    use std::time::Duration;

    const CURRENT: &str = env!("CARGO_PKG_VERSION");
    const BUNDLE_ID: &str = "com.clawd.pet";
    static CHECK_NOW: AtomicBool = AtomicBool::new(false);

    pub fn check_now() {
        CHECK_NOW.store(true, Relaxed);
    }

    fn versions_dir() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support").join(BUNDLE_ID).join("versions"))
    }

    /// Present while a version is starting up; left behind if it crashes.
    fn starting_marker(dir: &Path) -> PathBuf {
        dir.join("starting")
    }

    fn output(program: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(program).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Newest downloaded version above this one that has not crashed on start.
    fn newest_downloaded() -> Option<PathBuf> {
        let current = parse_version(CURRENT)?;
        fs::read_dir(versions_dir()?)
            .ok()?
            .flatten()
            .filter_map(|e| Some((parse_version(e.file_name().to_str()?)?, e.path())))
            .filter(|(v, dir)| {
                *v > current && dir.join("Clawd.app").is_dir() && !starting_marker(dir).exists()
            })
            .max_by_key(|(v, _)| *v)
            .map(|(_, dir)| dir)
    }

    fn launch(dir: &Path) -> bool {
        let marker = starting_marker(dir);
        if fs::write(&marker, "").is_err() {
            return false;
        }
        let app = dir.join("Clawd.app");
        let opened = Command::new("/usr/bin/open")
            .arg("-n")
            .arg(&app)
            .status()
            .is_ok_and(|s| s.success());
        opened
    }

    /// Call first thing in main. True if a newer copy was started instead.
    pub fn hand_over() -> bool {
        newest_downloaded().is_some_and(|dir| launch(&dir))
    }

    /// Once running for a while: this version works, and there should be only
    /// one Clawd.
    fn settle_in() {
        for _ in 0..10 {
            sleep(Duration::from_millis(500));
            if copies_running() <= 1 {
                break;
            }
        }
        if copies_running() > 1 {
            clear_marker();
            std::process::exit(0);
        }
        sleep(Duration::from_secs(5));
        clear_marker();
        remove_old_versions();
    }

    fn copies_running() -> usize {
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(BUNDLE_ID)).len()
    }

    fn clear_marker() {
        if let Some(dir) = versions_dir() {
            let _ = fs::remove_file(starting_marker(&dir.join(CURRENT)));
        }
    }

    fn remove_old_versions() {
        let (Some(dir), Some(current)) = (versions_dir(), parse_version(CURRENT)) else { return };
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_str().and_then(parse_version).is_some_and(|v| v < current) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    fn fetch(url: &str, to: &Path) -> bool {
        Command::new("/usr/bin/curl")
            .args(["-fsSL", "--proto", "=https", "--max-time", "120", "-o"])
            .arg(to)
            .arg(url)
            .status()
            .is_ok_and(|s| s.success())
    }

    /// Downloads and checks a newer version, if there is one.
    fn download(manifest_url: &str) -> Option<PathBuf> {
        let versions = versions_dir()?;
        fs::create_dir_all(&versions).ok()?;

        let manifest_file = versions.join("latest.json");
        if !fetch(manifest_url, &manifest_file) {
            return None;
        }
        let manifest: Manifest = serde_json::from_slice(&fs::read(&manifest_file).ok()?).ok()?;
        let version = parse_version(&manifest.version)?;
        if version <= parse_version(CURRENT)? {
            return None;
        }
        let dir = versions.join(format!("{}.{}.{}", version.0, version.1, version.2));
        if dir.exists() {
            // Already here: start it, unless it crashed last time
            return (dir.join("Clawd.app").is_dir() && !starting_marker(&dir).exists()).then_some(dir);
        }

        let work = versions.join("download");
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).ok()?;
        let unpacked = unpack(manifest_url, &manifest, &work);
        let ready = unpacked.is_some() && fs::remove_file(work.join("app.zip")).is_ok()
            && fs::rename(&work, &dir).is_ok();
        let _ = fs::remove_dir_all(&work);
        ready.then_some(dir)
    }

    fn unpack(manifest_url: &str, manifest: &Manifest, work: &Path) -> Option<()> {
        let zip = work.join("app.zip");
        if !fetch(&download_url(manifest_url, &manifest.file)?, &zip) {
            return None;
        }
        let sum = output("/usr/bin/shasum", &["-a", "256", zip.to_str()?])?;
        if !sum.split_whitespace().next()?.eq_ignore_ascii_case(&manifest.sha256) {
            return None;
        }
        output("/usr/bin/ditto", &["-x", "-k", zip.to_str()?, work.to_str()?])?;
        let app = work.join("Clawd.app");
        output("/usr/bin/codesign", &["--verify", "--deep", "--strict", app.to_str()?])?;
        let plist = app.join("Contents/Info.plist");
        let read = |key: &str| {
            output("/usr/bin/plutil", &["-extract", key, "raw", "-o", "-", plist.to_str()?])
        };
        (read("CFBundleShortVersionString")? == manifest.version
            && read("CFBundleIdentifier")? == BUNDLE_ID)
            .then_some(())
    }

    /// Runs for as long as Clawd does.
    pub fn run(app: tauri::AppHandle, manifest_url: String) {
        settle_in();
        loop {
            if let Some(dir) = download(&manifest_url) {
                if launch(&dir) {
                    app.exit(0);
                    return;
                }
            }
            for _ in 0..60 {
                sleep(Duration::from_secs(1));
                if CHECK_NOW.swap(false, Relaxed) {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(parse_version("3.10.0") > parse_version("3.9.9"));
        assert_eq!(parse_version("3.1"), None);
        assert_eq!(parse_version("3.1.0.1"), None);
        assert_eq!(parse_version("../3"), None);
    }

    #[test]
    fn downloads_stay_beside_the_manifest() {
        let m = "https://example.com/a/latest.json";
        assert_eq!(download_url(m, "Clawd-3.4.0.zip").as_deref(), Some("https://example.com/a/Clawd-3.4.0.zip"));
        for bad in ["../x.zip", "https://evil.example/x.zip", ".zip", "a/b.zip", "x.sh", "a?b.zip"] {
            assert_eq!(download_url(m, bad), None, "{bad}");
        }
        assert_eq!(download_url("http://example.com/latest.json", "a.zip"), None);
    }
}
