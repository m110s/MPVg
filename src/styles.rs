// src/styles.rs
pub const MAIN_CSS: &str = "
/* Glavni crni video area */
.video-area {
    background-color: #000000;
}

/* OSD Floating Header - koristi libadwaita .osd klasu za floating toolbars */
headerbar.osd {
    background: rgba(0, 0, 0, 0.8);
    color: white;
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 12px;
    margin: 12px;
    box-shadow: 0 4px 20px rgba(0, 0, 0, 0.6);
}

headerbar.osd * {
    color: #ffffff;
}

headerbar.osd button {
    background: transparent;
    border: none;
    color: #ffffff;
    border-radius: 6px;
    min-height: 32px;
    padding: 6px 12px;
}

headerbar.osd button:hover {
    background: rgba(255, 255, 255, 0.1);
}

headerbar.osd button:active {
    background: rgba(255, 255, 255, 0.2);
}

/* OSD Floating Controls - isto kao za video player controls */
.toolbar.osd {
    background: rgba(0, 0, 0, 0.8);
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 12px;
    margin: 20px;
    box-shadow: 0 6px 24px rgba(0, 0, 0, 0.5);
}

.toolbar.osd button {
    background: transparent;
    border: none;
    color: #ffffff;
    border-radius: 6px;
    min-width: 36px;
    min-height: 36px;
    margin: 0 2px;
}

.toolbar.osd button:hover {
    background: rgba(255, 255, 255, 0.15);
}

.toolbar.osd button:active {
    background: rgba(255, 255, 255, 0.25);
}

/* Time labels sa monospace fontom */
.toolbar.osd .numeric {
    color: #ffffff;
    font-family: 'SF Mono', 'Monaco', 'Inconsolata', 'Roboto Mono', monospace;
    font-size: 0.9em;
    margin: 0 8px;
    text-shadow: 0 1px 3px rgba(0, 0, 0, 0.7);
}

/* Seek bar u OSD toolbar */
.toolbar.osd scale {
    background: transparent;
    margin: 0 8px;
}

.toolbar.osd scale trough {
    background: rgba(255, 255, 255, 0.2);
    border-radius: 1px;
    min-height: 1px;
}

.toolbar.osd scale highlight {
    background: linear-gradient(90deg, #3584e4, #1c71d8);
    border-radius: 1px;
}

.toolbar.osd scale slider {
    background: #ffffff;
    border-radius: 50%;
    min-width: 16px;
    min-height: 16px;
    margin: -6px;
}

.toolbar.osd scale slider:hover {
    transform: scale(1.2);
    box-shadow: 0 0 0 4px rgba(255, 255, 255, 0.2);
}

/* Chapter markers on seekbar */
.toolbar.osd scale mark {
    background-color: rgba(255, 193, 7, 0.7);  /* Golden-orange */
    min-width: 3px;
    min-height: 8px;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.4);
}

/* General popover styling - works for all popovers (subtitle, audio, DLNA) */
/* Arrow and contents MUST have matching styles - arrow does not support box-shadow */
popover.background > arrow,
popover.background > contents {
    background: rgba(0, 0, 0, 0.65);
    border: 1px solid rgba(255, 255, 255, 0.25);
    box-shadow: none;
}

popover.background > contents {
    border-radius: 12px;
}

/* 3D depth effect on entire popover shape (arrow + contents unified) */
popover.background {
    filter: drop-shadow(0 4px 12px rgba(0, 0, 0, 0.7));
}

/* Popover contents - crna transparentna pozadina, beli tekst */
popover.background scrolledwindow,
popover.background scrolledwindow > viewport,
popover.background listbox,
popover.background list,
popover.background box,
popover.background entry,
popover.background searchbar,
popover.background search {
    background: transparent;
    color: #ffffff;
}

/* ListBox rows u popover */
popover.background listbox > row {
    background: transparent;
    color: #ffffff;
    border-radius: 6px;
}

popover.background listbox > row:hover {
    background: rgba(255, 255, 255, 0.1);
}

popover.background listbox > row:active {
    background: rgba(255, 255, 255, 0.15);
}

/* Labels u popover */
popover.background label {
    color: #ffffff;
}

/* Separator u popover */
popover.background separator {
    background: rgba(255, 255, 255, 0.1);
}

/* Volume Button popup - koristi OSD stil za floating popover */
volumebutton popover.osd {
    background: rgba(0, 0, 0, 0.9);
    border: 1px solid rgba(255, 255, 255, 0.15);
    border-radius: 12px;
    padding: 12px;
    margin: 6px;
    box-shadow: 0 8px 32px rgba(0, 0, 0, 0.6);
}

/* Forsiraj volume popup da bude iznad */
volumebutton popover {
    margin-top: -80px; /* Pomeri ga gore iznad dugmeta */
}

volumebutton popover.osd * {
    color: #ffffff;
    background: transparent;
}

volumebutton popover.osd scale {
    background: transparent;
    min-width: 120px;
}

volumebutton popover.osd scale trough {
    background: rgba(255, 255, 255, 0.2);
    border-radius: 3px;
    min-height: 6px;
}

volumebutton popover.osd scale highlight {
    background: linear-gradient(0deg, #3584e4, #1c71d8);
    border-radius: 3px;
}

volumebutton popover.osd scale slider {
    background: #ffffff;
    border: 2px solid rgba(0, 0, 0, 0.3);
    border-radius: 50%;
    min-width: 18px;
    min-height: 18px;
    margin: -6px;
}

/* AdwOverlaySplitView styling - kao u Celluloid */
overlay-split-view widget.sidebar-pane {
    background: rgba(0, 0, 0, 0.7);
    border-right: 1px solid rgba(255, 255, 255, 0.1);
}

overlay-split-view widget.content-pane {
    background: #000000;
}

/* Status page ostaje vidljiv */
statuspage {
    background: transparent;
}

statuspage * {
    color: #ffffff;
}

/* Window mora biti crn */
window {
    background-color: #000000;
}

/* Window controls u OSD header */
headerbar.osd windowcontrols button {
    background: transparent;
    border: none;
    color: #ffffff;
}

headerbar.osd windowcontrols button:hover {
    background: rgba(255, 255, 255, 0.1);
}

/* Animacije za smooth pojavljevanje */
@keyframes osd-fade-in {
    from {
        opacity: 0;
        transform: translateY(10px) scale(0.95);
    }
    to {
        opacity: 1;
        transform: translateY(0) scale(1);
    }
}

.toolbar.osd,
headerbar.osd {
    animation: osd-fade-in 300ms ease-out;
}
/* Window controls - okrugli hover samo za min/max/close */
headerbar.osd windowcontrols button {
    background: transparent;
    border: none;
    color: #ffffff;
    border-radius: 50%;
    min-width: 24px;  /* Smanji na veličinu dugmeta */
    min-height: 24px; /* Smanji na veličinu dugmeta */
    padding: 0;       /* Ukloni padding */
    outline: none;
    outline-style: none;
    outline-width: 0;
}

headerbar.osd windowcontrols button:hover {
    background: rgba(255, 255, 255, 0.1);
    border-radius: 50%;
    min-width: 24px;  /* Ista veličina */
    min-height: 24px; /* Ista veličina */
    padding: 0;
    outline: none;
    outline-style: none;
    outline-width: 0;
}

headerbar.osd windowcontrols button:focus {
    background: rgba(255, 255, 255, 0.1);
    border-radius: 50%;
    outline: none;
}

/* Seek preview popover - compact padding for thumbnail + timestamp */
popover.seek-preview-popover > contents {
    padding: 4px;
}

popover.seek-preview-popover label {
    font-size: 12px;
}

";
