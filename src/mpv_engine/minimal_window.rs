// Minimal test window - just GLArea + Open button
use gtk::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;
use std::cell::RefCell;
use super::mpv_wrapper::MpvWrapper;
use async_channel;

#[allow(dead_code)]
pub fn run() -> glib::ExitCode {
    gtk::init().expect("Failed to init GTK");

    let app = gtk::Application::new(Some("rs.mpvg.MinimalTest"), gio::ApplicationFlags::empty());

    app.connect_activate(|app| {
        let window = gtk::ApplicationWindow::new(app);
        window.set_title(Some("Minimal MPV Test"));
        window.set_default_size(1280, 720);

        let vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // GLArea for video
        let gl_area = gtk::GLArea::new();
        gl_area.set_vexpand(true);
        gl_area.set_hexpand(true);
        gl_area.set_auto_render(true); // Auto render + queue_render from callback
        gl_area.set_has_depth_buffer(false);
        gl_area.set_has_stencil_buffer(false);

        // MPV wrapper
        let mpv = Rc::new(RefCell::new(MpvWrapper::new().unwrap()));

        // Realize callback - init GL
        gl_area.connect_realize({
            let mpv = mpv.clone();
            let gl_area_weak = gl_area.downgrade();
            move |area| {
                println!("GLArea realized");
                area.make_current();

                let mut m = mpv.borrow_mut();
                if let Err(e) = m.initialize(&crate::config::Config::default()) {
                    eprintln!("MPV init failed: {}", e);
                    return;
                }

                // Set update callback BEFORE init_gl - schedule in main thread like Celluloid
                let (sender, receiver) = async_channel::unbounded::<()>();

                // Receiver in main thread - check for updates at ~60fps (16ms for stable timing)
                glib::timeout_add_local(std::time::Duration::from_millis(16), {
                    let gl_area_weak = gl_area_weak.clone();
                    move || {
                        // Check if there are any pending update signals
                        if receiver.try_recv().is_ok() {
                            // Drain any additional signals
                            while receiver.try_recv().is_ok() {}

                            if let Some(gl_area) = gl_area_weak.upgrade() {
                                gl_area.queue_render();
                            }
                        }
                        glib::ControlFlow::Continue
                    }
                });

                // Sender from mpv callback (any thread)
                m.set_update_callback(move || {
                    let _ = sender.try_send(());
                });

                if let Err(e) = m.init_gl() {
                    eprintln!("GL init failed: {}", e);
                    return;
                }
                println!("MPV + GL initialized");
            }
        });

        // Render callback - just for initial draw
        gl_area.connect_render({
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

        // Open button
        let open_btn = gtk::Button::with_label("Open Video");
        open_btn.connect_clicked({
            let window = window.clone();
            let mpv = mpv.clone();
            move |_| {
                let dialog = gtk::FileDialog::new();
                dialog.open(Some(&window), gio::Cancellable::NONE, {
                    let mpv = mpv.clone();
                    move |result| {
                        if let Ok(file) = result {
                            if let Some(path) = file.path() {
                                println!("Loading: {:?}", path);
                                if let Err(e) = mpv.borrow().load_file(path.to_str().unwrap(), None) {
                                    eprintln!("Load failed: {}", e);
                                }
                            }
                        }
                    }
                });
            }
        });

        vbox.append(&open_btn);
        vbox.append(&gl_area);
        window.set_child(Some(&vbox));
        window.present();
    });

    app.run()
}
