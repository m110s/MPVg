// Full UI window using MpvWrapper engine
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use std::cell::RefCell;
use super::mpv_wrapper::MpvWrapper;
use async_channel;

#[allow(dead_code)]
const APP_ID: &str = "rs.mpvg.MPVg";

#[allow(dead_code)]
pub fn run() -> glib::ExitCode {
    env_logger::init();
    println!("Starting MPVg Player with MpvWrapper");

    gtk::init().expect("Failed to initialize GTK");
    adw::init().expect("Failed to initialize libadwaita");

    let app = adw::Application::new(Some(APP_ID), gio::ApplicationFlags::HANDLES_OPEN);

    app.connect_activate(|app| {
        let window = adw::ApplicationWindow::new(app);
        window.set_title(Some("MPVg Player"));
        window.set_default_size(1280, 720);

        let mpv = Rc::new(RefCell::new(MpvWrapper::new().unwrap()));

        // === Video Widget ===
        let video_widget = gtk::GLArea::new();
        video_widget.set_vexpand(true);
        video_widget.set_hexpand(true);
        video_widget.set_auto_render(true);
        video_widget.set_has_depth_buffer(false);
        video_widget.set_has_stencil_buffer(false);

        // === Status Page (shown when no video) ===
        let status_page = adw::StatusPage::new();
        status_page.set_title("Welcome to MPVg");
        status_page.set_description(Some("Press Open or drag your video file here."));
        status_page.set_icon_name(Some("video-x-generic-symbolic"));
        status_page.set_vexpand(true);
        status_page.set_valign(gtk::Align::Center);

        // === Stack for video/status ===
        let video_stack = gtk::Stack::new();
        video_stack.set_vexpand(true);
        video_stack.set_hexpand(true);
        video_stack.add_child(&video_widget);
        video_stack.add_child(&status_page);
        video_stack.set_visible_child(&status_page);

        // === Main video area ===
        let video_area = gtk::Box::new(gtk::Orientation::Vertical, 0);
        video_area.set_vexpand(true);
        video_area.set_hexpand(true);
        video_area.add_css_class("video-area");
        video_area.append(&video_stack);

        // === Overlay for controls ===
        let main_overlay = gtk::Overlay::new();
        main_overlay.set_child(Some(&video_area));

        // === Control bar ===
        let control_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        control_bar.add_css_class("control-bar");
        control_bar.set_margin_start(12);
        control_bar.set_margin_end(12);
        control_bar.set_margin_top(6);
        control_bar.set_margin_bottom(6);

        let play_button = gtk::Button::from_icon_name("media-playback-start-symbolic");
        play_button.add_css_class("circular");

        let open_button = gtk::Button::from_icon_name("document-open-symbolic");
        open_button.add_css_class("circular");
        open_button.set_tooltip_text(Some("Open Video"));

        let time_label = gtk::Label::new(Some("00:00 / 00:00"));
        time_label.set_margin_start(12);

        let seek_bar = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        seek_bar.set_hexpand(true);
        seek_bar.set_draw_value(false);

        #[allow(deprecated)]
        let volume_button = gtk::VolumeButton::new();

        control_bar.append(&play_button);
        control_bar.append(&open_button);
        control_bar.append(&time_label);
        control_bar.append(&seek_bar);
        control_bar.append(&volume_button);

        // Overlay controls at bottom
        main_overlay.add_overlay(&control_bar);
        control_bar.set_valign(gtk::Align::End);
        control_bar.set_halign(gtk::Align::Fill);

        // === Header bar ===
        let header_bar = adw::HeaderBar::new();

        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("open-menu-symbolic");
        header_bar.pack_end(&menu_button);

        // === Main layout ===
        let main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        main_box.append(&header_bar);
        main_box.append(&main_overlay);

        window.set_content(Some(&main_box));

        // === MPV Initialization ===
        video_widget.connect_realize({
            let mpv = mpv.clone();
            let video_widget_weak = video_widget.downgrade();
            move |area| {
                println!("GLArea realized - initializing MPV");
                area.make_current();

                let mut m = mpv.borrow_mut();
                if let Err(e) = m.initialize(&crate::config::Config::default()) {
                    eprintln!("MPV init failed: {}", e);
                    return;
                }

                // Setup update callback with async_channel for thread safety
                let (sender, receiver) = async_channel::unbounded::<()>();

                // Receiver in main thread
                glib::timeout_add_local(std::time::Duration::from_millis(16), {
                    let video_widget_weak = video_widget_weak.clone();
                    move || {
                        if receiver.try_recv().is_ok() {
                            while receiver.try_recv().is_ok() {}

                            if let Some(video_widget) = video_widget_weak.upgrade() {
                                video_widget.queue_render();
                            }
                        }
                        glib::ControlFlow::Continue
                    }
                });

                // Sender from mpv callback
                m.set_update_callback(move || {
                    let _ = sender.try_send(());
                });

                if let Err(e) = m.init_gl() {
                    eprintln!("GL init failed: {}", e);
                    return;
                }
                println!("MPV + GL initialized successfully");
            }
        });

        // === Render callback ===
        video_widget.connect_render({
            let mpv = mpv.clone();
            move |area, _ctx| {
                let width = area.width();
                let height = area.height();

                if width > 0 && height > 0 {
                    let mut m = mpv.borrow_mut();
                    if m.check_update() {
                        m.render_frame(width, height);
                    }
                }

                glib::Propagation::Stop
            }
        });

        // === Open button ===
        open_button.connect_clicked({
            let window = window.clone();
            let mpv = mpv.clone();
            let video_stack = video_stack.clone();
            let video_widget = video_widget.clone();
            move |_| {
                let dialog = gtk::FileDialog::new();
                dialog.open(Some(&window), gio::Cancellable::NONE, {
                    let mpv = mpv.clone();
                    let video_stack = video_stack.clone();
                    let video_widget = video_widget.clone();
                    move |result| {
                        if let Ok(file) = result {
                            if let Some(path) = file.path() {
                                println!("Loading: {:?}", path);
                                if let Err(e) = mpv.borrow().load_file(path.to_str().unwrap(), None) {
                                    eprintln!("Load failed: {}", e);
                                } else {
                                    video_stack.set_visible_child(&video_widget);
                                }
                            }
                        }
                    }
                });
            }
        });

        window.present();
    });

    app.run()
}
