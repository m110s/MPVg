//! Keyboard Shortcuts (Linux: AdwShortcutsDialog): Playback, Seeking, Volume, Display
//! as on Linux, plus the general shortcuts.

use crate::settings_ui::{KeySection, Keys, SETTINGS_KEYS, Section, shortcut_sections};

const SECTIONS: &[KeySection] = &[
    (
        "Playback",
        &[
            ("Play / Pause", Keys::Strokes(&["space"])),
            ("Play / Pause", Keys::Label("Right click on the video")),
            ("Open Video", Keys::Strokes(&["ctrl-o"])),
        ],
    ),
    (
        "Seeking",
        &[
            ("Back / Forward 5 s", Keys::Strokes(&["left", "right"])),
            ("Back / Forward 1 min", Keys::Strokes(&["shift-left", "shift-right"])),
            ("Next / Previous Chapter", Keys::Strokes(&["up", "down"])),
        ],
    ),
    (
        "Volume",
        &[
            ("Volume Up / Down", Keys::Strokes(&["+", "-"])),
            ("Volume Up / Down", Keys::Label("Mouse wheel on the video")),
            ("Mute", Keys::Strokes(&["m"])),
        ],
    ),
    (
        "Display",
        &[
            ("Fullscreen", Keys::Strokes(&["f", "f11"])),
            ("Fullscreen", Keys::Label("Double click on the video")),
            ("Statistics", Keys::Strokes(&["shift-i"])),
            ("Close Menu / Exit Fullscreen", Keys::Strokes(&["escape"])),
        ],
    ),
    (
        "General",
        &[
            ("Settings", Keys::Strokes(&["ctrl-,"])),
            ("Keyboard Shortcuts", Keys::Strokes(&["ctrl-?"])),
            ("Quit", Keys::Strokes(&["ctrl-q"])),
        ],
    ),
    SETTINGS_KEYS,
];

/// Settings › Keyboard shortcuts
pub fn sections() -> Vec<Section> {
    shortcut_sections(SECTIONS)
}
