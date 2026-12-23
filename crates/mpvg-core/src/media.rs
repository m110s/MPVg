//! Files and folders: which files are videos, folder listing for the Open popover,
//! the next video in a folder ("Play next in folder"), time labels, watch-later folder.

use std::path::{Path, PathBuf};

/// Video files (Open dialog filter, folder browsing, "Play next in folder")
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "avi", "webm", "mov", "flv", "wmv", "m4v", "ts", "mpg", "mpeg", "3gp", "ogv", "m2ts",
];

/// Subtitle files (drag and drop, Load in the subtitle menu)
pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "vtt", "sub"];

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.contains(&e.to_lowercase().as_str()))
}

pub fn is_video_file(path: &Path) -> bool {
    has_extension(path, VIDEO_EXTENSIONS)
}

pub fn is_subtitle_file(path: &Path) -> bool {
    has_extension(path, SUBTITLE_EXTENSIONS)
}

/// `H:MM:SS` with hours, `MM:SS` without
pub fn format_time(seconds: f64, show_hours: bool) -> String {
    let total_secs = seconds.max(0.0) as i64;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if show_hours {
        format!("{:01}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

/// One entry of a browsed folder
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

/// Folder contents for the Open popover: subfolders first, then video files, each
/// sorted by name (case-insensitive). Hidden entries (starting with '.') are skipped.
pub fn list_folder(dir: &Path) -> std::io::Result<Vec<FolderEntry>> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for e in std::fs::read_dir(dir)?.filter_map(|e| e.ok()) {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            dirs.push(FolderEntry { path, name, is_dir: true });
        } else if is_video_file(&path) {
            files.push(FolderEntry { path, name, is_dir: false });
        }
    }
    dirs.sort_by_key(|e| e.name.to_lowercase());
    files.sort_by_key(|e| e.name.to_lowercase());
    dirs.extend(files);
    Ok(dirs)
}

/// Find the next video file in the same folder, sorted alphabetically (case-insensitive).
/// Returns None if current file is the last or only video in the folder.
pub fn find_next_video_in_folder(current: &Path) -> Option<String> {
    let parent = current.parent()?;
    let current_name = current.file_name()?.to_str()?;

    let mut videos: Vec<PathBuf> = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_video_file(p))
        .collect();
    videos.sort_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());

    let current_idx = videos
        .iter()
        .position(|v| v.file_name().and_then(|n| n.to_str()) == Some(current_name))?;
    videos.get(current_idx + 1).map(|p| p.to_string_lossy().to_string())
}

/// mpv's watch-later folder: `<config>/mpvg/watch_later` (Linux ~/.config, Windows %APPDATA%)
pub fn watch_later_dir() -> PathBuf {
    let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    path.push("mpvg");
    path.push("watch_later");
    path
}

/// Keeps at most `max_files` watch-later files, deleting the oldest
pub fn cleanup_watch_later_dir(max_files: usize) {
    let entries: Vec<_> = match std::fs::read_dir(watch_later_dir()) {
        Ok(rd) => rd.filter_map(|e| e.ok()).collect(),
        Err(_) => return,
    };
    if entries.len() <= max_files {
        return;
    }
    let mut files: Vec<_> = entries
        .into_iter()
        .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
        .collect();
    files.sort_by_key(|(_, mtime)| *mtime);
    let to_remove = files.len().saturating_sub(max_files);
    for (path, _) in files.iter().take(to_remove) {
        let _ = std::fs::remove_file(path);
    }
}

/// Chapter start times as mpv reports them are relative to the file start and can be
/// slightly negative (an MKV starting at 0.083 s puts chapter 1 at -0.083 s): keep
/// t > -1 and clamp to 0, drop the rest.
pub fn normalize_chapter_time(t: f64) -> Option<f64> {
    (t.is_finite() && t > -1.0).then(|| t.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_labels() {
        assert_eq!(format_time(0.0, false), "00:00");
        assert_eq!(format_time(75.9, false), "01:15");
        assert_eq!(format_time(3725.0, true), "1:02:05");
        assert_eq!(format_time(-3.0, false), "00:00");
    }

    #[test]
    fn folder_listing_and_next_video() {
        let dir = std::env::temp_dir().join(format!("mpvg-core-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in ["b.mkv", "A.mp4", "c.txt", "d.SRT", "e.M2TS"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let names: Vec<String> = list_folder(&dir).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["Sub", "A.mp4", "b.mkv", "e.M2TS"]);
        assert_eq!(find_next_video_in_folder(&dir.join("A.mp4")).as_deref(), dir.join("b.mkv").to_str());
        assert_eq!(find_next_video_in_folder(&dir.join("e.M2TS")), None);
        assert!(is_subtitle_file(&dir.join("d.SRT")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chapter_times() {
        assert_eq!(normalize_chapter_time(-0.083), Some(0.0));
        assert_eq!(normalize_chapter_time(12.5), Some(12.5));
        assert_eq!(normalize_chapter_time(-2.0), None);
        assert_eq!(normalize_chapter_time(f64::NAN), None);
    }
}
