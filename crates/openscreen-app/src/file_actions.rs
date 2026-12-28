//! Cross-platform file reveal, raw-copy, and latest-recording helpers (`#1817`).
//!
//! Shared SSOT implementation used by Windows, macOS, and Linux for:
//! - Right-click Media Library cards, Timeline clip grip strips, and Export Done cards
//! - System Tray idle menu ("Open Recordings Folder" / "Reveal Latest Recording")
//! - Atomic "Save raw copy" without re-encoding or risking self-overwrite / symlink escapes.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Context, Result};

const ALLOWED_RAW_COPY_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "wav", "mp3", "m4a", "aac", "ogg", "flac", "png", "jpg", "jpeg",
    "webp",
];

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// True when `path` carries a media file extension allowed for "Save raw copy".
pub fn is_allowed_raw_copy_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|ext| ALLOWED_RAW_COPY_EXTENSIONS.contains(&ext.as_str()))
}

/// Default filename offered in the Save dialog for "Save raw copy".
pub fn suggested_raw_copy_filename(source: &Path) -> String {
    source
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "recording.mp4".to_owned())
}

fn same_existing_file(source: &Path, dest: &Path) -> bool {
    let Ok(src_canon) = fs::canonicalize(source) else {
        return false;
    };
    let Ok(dst_canon) = fs::canonicalize(dest) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(sm), Ok(dm)) = (fs::metadata(&src_canon), fs::metadata(&dst_canon)) {
            if sm.dev() == dm.dev() && sm.ino() == dm.ino() {
                return true;
            }
        }
    }
    #[cfg(windows)]
    {
        let a = src_canon.to_string_lossy().to_ascii_lowercase();
        let b = dst_canon.to_string_lossy().to_ascii_lowercase();
        if a == b {
            return true;
        }
    }
    src_canon == dst_canon
}

/// Copy a raw media file directly to `dest` without re-encoding (`#1817`).
///
/// Hardening matching PR #1817:
/// - Rejects symlinks and non-regular source files (`symlink_metadata`)
/// - Refuses overwriting the source recording itself (including case-insensitive & hardlink aliases)
/// - Streams to a hidden temp sibling in `dest`'s parent and renames atomically (no partial file
///   left behind on error or cancellation).
pub fn save_raw_copy(source: &Path, dest: &Path) -> Result<u64> {
    if !is_allowed_raw_copy_extension(source) {
        bail!("File type is not allowed for raw copy");
    }
    let meta = fs::symlink_metadata(source)
        .with_context(|| format!("Source file not found: {}", source.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!("Only plain media files can be copied");
    }
    if same_existing_file(source, dest) {
        bail!("The copy cannot replace the recording itself");
    }
    if let Ok(dst_meta) = fs::symlink_metadata(dest) {
        if dst_meta.file_type().is_symlink() || dst_meta.is_dir() {
            bail!("Destination cannot be a symlink or folder");
        }
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| anyhow::anyhow!("Invalid destination path"))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Could not create destination folder {}", parent.display()))?;

    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(
        ".openscreen-rawcopy-{}-{}.tmp",
        std::process::id(),
        seq
    ));

    let copy_res: io::Result<u64> = (|| {
        let mut reader = fs::File::open(source)?;
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        let bytes = io::copy(&mut reader, &mut writer)?;
        writer.sync_all()?;
        Ok(bytes)
    })();

    let bytes = match copy_res {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_file(&temp_path);
            return Err(err).context("Failed copying raw media file");
        }
    };

    // Atomic replace: on Windows `fs::rename` fails when `dest` already exists unless removed
    // or replaced via MoveFileEx; do clean swap with fallback cleanup on error.
    let replace_res = replace_file_atomically(&temp_path, dest);
    if let Err(err) = replace_res {
        let _ = fs::remove_file(&temp_path);
        return Err(err).context("Failed saving raw copy to destination");
    }
    Ok(bytes)
}

fn replace_file_atomically(temp_path: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(temp_path, dest) {
        Ok(()) => Ok(()),
        Err(err) if dest.exists() => {
            // On Windows, `rename` cannot overwrite an existing file directly.
            let backup = temp_path.with_extension("bak");
            if fs::rename(dest, &backup).is_ok() {
                match fs::rename(temp_path, dest) {
                    Ok(()) => {
                        let _ = fs::remove_file(&backup);
                        Ok(())
                    }
                    Err(rename_err) => {
                        let _ = fs::rename(&backup, dest);
                        Err(rename_err)
                    }
                }
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

/// Find the newest primary recording in `recordings_dir` for the tray's "Reveal Latest Recording"
/// item (`#1817`), skipping `.openscreen` project files and `-webcam.*` / `-voice.wav` / `-system.wav`
/// sidecars.
pub fn latest_recording_path(recordings_dir: &Path) -> Option<PathBuf> {
    let entries = crate::recordings_store::scan_recordings_dir(recordings_dir);
    for entry in entries {
        if entry.is_project {
            continue;
        }
        let stem = entry
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if stem.ends_with("-webcam") || stem.ends_with("-voice") || stem.ends_with("-system") {
            continue;
        }
        if fs::symlink_metadata(&entry.path)
            .ok()
            .is_some_and(|m| m.is_file() && !m.file_type().is_symlink())
        {
            return Some(entry.path);
        }
    }
    None
}

/// Reveal `path` in the OS file manager (Explorer / Finder / FileManager1 / xdg-open).
/// If `path` is a directory, opens it; if `path` is missing, falls back to its existing parent dir.
pub fn reveal_in_folder(path: &Path) -> Result<()> {
    let target = if path.exists() {
        path.to_path_buf()
    } else if let Some(parent) = path.parent().filter(|p| p.is_dir()) {
        parent.to_path_buf()
    } else {
        bail!("Path does not exist: {}", path.display());
    };

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let normalized = target.to_string_lossy().replace('/', "\\");
        let mut cmd = std::process::Command::new("explorer.exe");
        cmd.creation_flags(CREATE_NO_WINDOW);
        if target.is_file() {
            cmd.raw_arg(format!("/select,\"{normalized}\""));
        } else {
            cmd.arg(&normalized);
        }
        cmd.spawn().context("Failed launching Explorer")?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if target.is_file() {
            cmd.arg("-R").arg(&target);
        } else {
            cmd.arg(&target);
        }
        cmd.spawn().context("Failed launching Finder")?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if target.is_file() {
            let uri = format!("file://{}", target.to_string_lossy());
            let dbus_ok = std::process::Command::new("dbus-send")
                .args([
                    "--session",
                    "--dest=org.freedesktop.FileManager1",
                    "--type=method_call",
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1.ShowItems",
                    &format!("array:string:{uri}"),
                    "string:",
                ])
                .status()
                .is_ok_and(|s| s.success());
            if dbus_ok {
                return Ok(());
            }
            if let Some(parent) = target.parent() {
                std::process::Command::new("xdg-open")
                    .arg(parent)
                    .spawn()
                    .context("Failed launching xdg-open")?;
                return Ok(());
            }
        }
        std::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
            .context("Failed launching xdg-open")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_raw_copy_copies_atomically_refuses_self_overwrite_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-rawcopy-test-{}",
            openscreen_core::store::next_unique_id("rc")
        ));
        let src_dir = dir.join("src");
        let dst_dir = dir.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let src = src_dir.join("take.mp4");
        fs::write(&src, b"raw-video-payload").unwrap();

        // Refuses self-overwrite
        assert!(save_raw_copy(&src, &src).is_err());

        // Atomic copy to new file
        let dst = dst_dir.join("copy.mp4");
        let copied = save_raw_copy(&src, &dst).unwrap();
        assert_eq!(copied, b"raw-video-payload".len() as u64);
        assert_eq!(fs::read(&dst).unwrap(), b"raw-video-payload");

        // Atomic overwrite of existing file
        fs::write(&src, b"updated-payload-1234").unwrap();
        save_raw_copy(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"updated-payload-1234");

        // Zero temp artifacts left behind
        let leftover: Vec<_> = fs::read_dir(&dst_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".openscreen-"))
            .collect();
        assert!(leftover.is_empty(), "leftover temp files: {leftover:?}");

        // Rejects disallowed extension
        let txt = src_dir.join("notes.txt");
        fs::write(&txt, b"nope").unwrap();
        assert!(save_raw_copy(&txt, &dst_dir.join("notes.txt")).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn latest_recording_path_skips_projects_and_sidecars() {
        let dir = std::env::temp_dir().join(format!(
            "openscreen-latest-rec-{}",
            openscreen_core::store::next_unique_id("lr")
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("proj.openscreen"), b"{}").unwrap();
        fs::write(dir.join("take-1-webcam.mp4"), b"cam").unwrap();
        fs::write(dir.join("take-1-voice.wav"), b"v").unwrap();
        fs::write(dir.join("take-1-system.wav"), b"s").unwrap();
        assert_eq!(latest_recording_path(&dir), None);

        let primary = dir.join("take-1.mp4");
        fs::write(&primary, b"screen").unwrap();
        assert_eq!(latest_recording_path(&dir), Some(primary));

        let _ = fs::remove_dir_all(&dir);
    }
}
