//! Audio / subtitle tracks and chapters as mpv reports them, and the labels the menus
//! show (same rules as the GTK version).

/// One entry of mpv's `track-list` (audio or sub)
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: i64,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub selected: bool,
    /// File name of an external track (subtitle file next to the video, or added via Load)
    pub external_filename: Option<String>,
}

/// One entry of mpv's `chapter-list`
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub time: f64,
    pub title: Option<String>,
}

/// Menu label: `title (lang)`. External files: mpv's title is just the leftover of the
/// file name (e.g. "srt"), so they show "External (lang)" / "External (SRT)" instead
/// (the full file name is the tooltip).
pub fn track_label(track: &Track) -> String {
    if let Some(file) = &track.external_filename {
        let ext = file.rsplit('.').next().unwrap_or("");
        let title = track.title.as_deref().filter(|t| !t.eq_ignore_ascii_case(ext) && !t.is_empty());
        return match (title, &track.lang) {
            (Some(t), Some(lang)) => format!("{} ({})", t, lang),
            (Some(t), None) => t.to_string(),
            (None, Some(lang)) => format!("External ({})", lang),
            (None, None) => format!("External ({})", ext.to_uppercase()),
        };
    }
    match (&track.title, &track.lang) {
        (Some(title), Some(lang)) => format!("{} ({})", title, lang),
        (Some(title), None) => title.clone(),
        (None, Some(lang)) => format!("Track {} ({})", track.id, lang),
        (None, None) => format!("Track {}", track.id),
    }
}

/// Last path component of a file name or URL (`/` and `\` separators)
pub fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Window title: mpv's `media-title` when the file has an explicit title (or DLNA's forced
/// title), otherwise the file name without its extension.
pub fn display_title(media_title: Option<&str>, filename: Option<&str>) -> Option<String> {
    let stem = |f: &str| {
        std::path::Path::new(f)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(f)
            .to_string()
    };
    match (media_title.filter(|t| !t.is_empty()), filename.filter(|f| !f.is_empty())) {
        (Some(t), Some(f)) if t == f => Some(stem(f)),
        (Some(t), _) => Some(t.to_string()),
        (None, Some(f)) => Some(stem(f)),
        (None, None) => None,
    }
}

/// Chapter at `time` (the last one starting at or before it)
pub fn chapter_at(chapters: &[Chapter], time: f64) -> Option<&Chapter> {
    chapters.iter().rev().find(|c| c.time <= time + 0.001)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: i64, title: Option<&str>, lang: Option<&str>, ext: Option<&str>) -> Track {
        Track {
            id,
            title: title.map(Into::into),
            lang: lang.map(Into::into),
            selected: false,
            external_filename: ext.map(Into::into),
        }
    }

    #[test]
    fn labels() {
        assert_eq!(track_label(&t(1, Some("Main, 5.1"), Some("eng"), None)), "Main, 5.1 (eng)");
        assert_eq!(track_label(&t(2, None, Some("srp"), None)), "Track 2 (srp)");
        assert_eq!(track_label(&t(3, None, None, None)), "Track 3");
        assert_eq!(track_label(&t(4, Some("srt"), None, Some("movie.srt"))), "External (SRT)");
        assert_eq!(track_label(&t(5, Some("srt"), Some("sr"), Some("movie.sr.srt"))), "External (sr)");
        assert_eq!(track_label(&t(6, Some("Forced"), None, Some("movie.ass"))), "Forced");
    }

    #[test]
    fn titles() {
        assert_eq!(display_title(Some("a.b.mkv"), Some("a.b.mkv")).as_deref(), Some("a.b"));
        assert_eq!(display_title(Some("Film (2012)"), Some("film.mkv")).as_deref(), Some("Film (2012)"));
        assert_eq!(display_title(None, Some("x.mp4")).as_deref(), Some("x"));
        assert_eq!(display_title(Some(""), None), None);
        assert_eq!(file_name_of(r"C:\Videos\a.srt"), "a.srt");
        assert_eq!(file_name_of("/home/a/b.srt"), "b.srt");
    }

    #[test]
    fn chapter_lookup() {
        let ch = vec![
            Chapter { time: 0.0, title: Some("One".into()) },
            Chapter { time: 60.0, title: Some("Two".into()) },
        ];
        assert_eq!(chapter_at(&ch, 59.9).and_then(|c| c.title.as_deref()), Some("One"));
        assert_eq!(chapter_at(&ch, 60.0).and_then(|c| c.title.as_deref()), Some("Two"));
    }
}
