//! Video in GPUI: the latest mpv frame as a `RenderImage`, painted in a canvas.
//!
//! `Video` lives in the app view. `start()` connects the player's wake-ups to the view
//! (frame → new image + repaint, events → `on_events`). Each frame is a new image in
//! GPUI's atlas; the previous one is released with `Window::drop_image` (GPUI frees it
//! once no frame still shows it).

use super::player::{Player, VideoFrame, Wake};
use gpui_kit::*;
use smallvec::SmallVec;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Default)]
pub struct Video {
    pub player: Option<Rc<Player>>,
    /// Why the player could not start (libmpv / OpenGL missing)
    pub error: Option<String>,
    image: Option<Arc<RenderImage>>,
    /// Frame counter (for the stats in debug builds)
    pub frames: u64,
    /// Nothing is playing: frames that still arrive from the stopped file are not shown
    pub hidden: bool,
    /// The window mpv draws into by itself (no `image` then)
    #[cfg(windows)]
    window: Option<Rc<super::window::VideoWindow>>,
}

fn to_image(frame: VideoFrame) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    let frames: SmallVec<[image::Frame; 1]> = SmallVec::from_elem(image::Frame::new(buffer), 1);
    Some(Arc::new(RenderImage::new(frames)))
}

impl Video {
    /// Starts mpv. `on_events` runs on the UI thread when mpv has events
    /// (`Player::drain_events`). Frames repaint the view by themselves.
    pub fn start<V: 'static>(
        &mut self,
        config: &mpvg_core::config::Config,
        window: &mut Window,
        cx: &mut Context<V>,
        video: impl Fn(&mut V) -> &mut Video + 'static,
        on_events: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Wake>();
        // One queued wake-up per kind is enough: the UI reads everything that is there
        let frame_queued = Arc::new(AtomicBool::new(false));
        let events_queued = Arc::new(AtomicBool::new(false));
        let (fq, eq) = (frame_queued.clone(), events_queued.clone());
        let notify = move |wake: Wake| {
            let flag = if wake == Wake::Frame { &fq } else { &eq };
            if !flag.swap(true, Ordering::AcqRel) {
                let _ = tx.unbounded_send(wake);
            }
        };
        #[allow(unused_mut)]
        let mut wid = None;
        #[cfg(windows)]
        if super::native_window() {
            self.window = super::window::VideoWindow::new(window).map(Rc::new);
            wid = self.window.as_ref().map(|w| w.id());
        }
        match Player::new(config, wid, notify) {
            Ok(p) => self.player = Some(Rc::new(p)),
            Err(e) => {
                crate::app_log!("[mpv] {e}");
                self.error = Some(e);
                return;
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(wake) = rx.next().await {
                let ok = this.update_in(cx, |view, window, cx| match wake {
                    Wake::Frame => {
                        frame_queued.store(false, Ordering::Release);
                        let v = video(view);
                        let Some(frame) = v.player.as_ref().and_then(|p| p.take_frame()) else { return };
                        if let Some(img) = to_image(frame) {
                            if let Some(old) = v.image.replace(img) {
                                let _ = window.drop_image(old);
                            }
                            v.frames += 1;
                            cx.notify();
                        }
                    }
                    Wake::Events => {
                        events_queued.store(false, Ordering::Release);
                        on_events(view, window, cx);
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// mpv's own window shows the video: nothing may be painted over it
    pub fn see_through(&self) -> bool {
        #[cfg(windows)]
        return self.window.is_some() && !self.hidden && self.player.as_ref().is_some_and(|p| p.observed().vo_configured);
        #[cfg(not(windows))]
        false
    }

    /// Something else takes the whole window: mpv's own window must not be under it.
    /// `element` brings it back.
    pub fn cover(&self) {
        #[cfg(windows)]
        if let Some(native) = &self.window {
            native.place(None);
        }
    }

    /// Drops the shown frame (no video: the area is drawn empty)
    pub fn clear(&mut self, window: &mut Window) {
        if let Some(old) = self.image.take() {
            let _ = window.drop_image(old);
        }
    }

    /// The video area: reports its size to the player and paints the latest frame,
    /// scaled to fit (while the size changes the last frame is scaled, not stretched)
    pub fn element(&self) -> impl IntoElement {
        let player = self.player.clone();
        let image = if self.hidden { None } else { self.image.clone() };
        #[cfg(windows)]
        let (native, hidden) = (self.window.clone(), self.hidden);
        canvas(
            move |bounds, window, _| {
                #[cfg(windows)]
                if let Some(native) = &native {
                    let scale = window.scale_factor();
                    let px = |v: Pixels| (f32::from(v) * scale).round() as i32;
                    let (x, y, w, h) = (px(bounds.origin.x), px(bounds.origin.y), px(bounds.size.width), px(bounds.size.height));
                    native.place((!hidden).then_some((x, y, w, h)));
                    return;
                }
                if let Some(p) = &player {
                    let scale = window.scale_factor();
                    let w = (f32::from(bounds.size.width) * scale).round().max(0.) as u32;
                    let h = (f32::from(bounds.size.height) * scale).round().max(0.) as u32;
                    p.set_target_size(w, h);
                }
            },
            move |bounds, _, window, _| {
                let Some(img) = image else { return };
                let size = img.size(0);
                let (iw, ih) = (size.width.0 as f32, size.height.0 as f32);
                if iw <= 0. || ih <= 0. {
                    return;
                }
                let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let k = (bw / iw).min(bh / ih);
                let (w, h) = (iw * k, ih * k);
                let image_bounds = Bounds::new(
                    point(bounds.origin.x + px((bw - w) / 2.), bounds.origin.y + px((bh - h) / 2.)),
                    gpui_kit::size(px(w), px(h)),
                );
                let _ = window.paint_image(bounds, image_bounds, Corners::default(), img, 0, false);
            },
        )
        .size_full()
    }
}
