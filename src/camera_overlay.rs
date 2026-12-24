//! "Take photo": a card over the note with the camera's live picture.
//! Space (or the round button) takes the photo and holds it; Enter / Use
//! puts it in the note, at the caret's block, as a JPEG in `assets/`;
//! Space / Retake goes back to the live picture. Escape or a click outside
//! closes, and the camera turns off with it.
//!
//! The live picture is mirrored, as a mirror would show you (FaceTime
//! does the same); the photo saved is not.

use crate::app::Workspace;
use crate::design::{Pointer, color};
use gpui::prelude::FluentBuilder;
use gpui::*;
use learning_skills_camera::{Camera, Event, Frame};

/// What the camera sent, ready for the UI thread: a frame comes with its
/// image already made (mirroring 720p takes milliseconds: not on the UI
/// thread).
pub enum Incoming {
    Started(String),
    Failed(String),
    Frame(Frame, Arc<RenderImage>),
}
use std::sync::Arc;

pub struct CameraState {
    /// Dropped (camera off) when the card closes.
    _camera: Camera,
    _pump: Task<()>,
    pub focus: FocusHandle,
    status: Status,
    /// The newest frame, and how it's drawn.
    live: Option<(Frame, Arc<RenderImage>)>,
    /// The photo taken, held while Use / Retake is decided.
    shot: Option<(Frame, Arc<RenderImage>)>,
}

enum Status {
    Starting,
    Live { name: String },
    Failed(String),
}

impl CameraState {
    /// Start the camera; its frames come in through `ws.on_camera_event`.
    pub fn start(cx: &mut Context<Workspace>) -> Self {
        // Room for two: a frame the UI hasn't taken yet is replaced by
        // dropping the next, never queued up behind.
        let (tx, rx) = async_channel::bounded(2);
        let camera = Camera::start(tx);
        let pump = cx.spawn(async move |ws, cx| {
            while let Ok(ev) = rx.recv().await {
                let inc = match ev {
                    Event::Started { name } => Incoming::Started(name),
                    Event::Failed(e) => Incoming::Failed(e.to_string()),
                    Event::Frame(f) => {
                        cx.background_spawn(async move {
                            let img = to_image(&f);
                            Incoming::Frame(f, img)
                        })
                        .await
                    }
                };
                if ws.update(cx, |ws, cx| ws.on_camera_event(inc, cx)).is_err() {
                    break;
                }
            }
        });
        Self { _camera: camera, _pump: pump, focus: cx.focus_handle(), status: Status::Starting, live: None, shot: None }
    }

    pub fn has_shot(&self) -> bool {
        self.shot.is_some()
    }

    /// Hold the newest frame as the photo.
    pub fn snap(&mut self) {
        if let Some(live) = self.live.clone() {
            self.shot = Some(live);
        }
    }

    pub fn retake(&mut self, cx: &mut App) {
        if let Some((_, img)) = self.shot.take() {
            release(img, &self.live, cx);
        }
    }

    /// The photo, as the JPEG to save.
    pub fn photo_jpeg(&self) -> Option<Result<Vec<u8>, String>> {
        self.shot.as_ref().map(|(f, _)| learning_skills_camera::encode_jpeg(f, 90))
    }

    pub fn on_event(&mut self, ev: Incoming, cx: &mut App) {
        match ev {
            Incoming::Started(name) => self.status = Status::Live { name },
            Incoming::Failed(e) => self.status = Status::Failed(e),
            Incoming::Frame(frame, img) => {
                if let Some((_, old)) = self.live.replace((frame, img)) {
                    release(old, &self.shot, cx);
                }
            }
        }
    }

    /// Every picture this card drew leaves GPUI's texture cache.
    pub fn close(mut self, cx: &mut App) {
        let live = self.live.take();
        let shot = self.shot.take();
        for (_, img) in live.into_iter().chain(shot) {
            cx.drop_image(img, None);
        }
    }
}

/// Drop `img` from the texture cache unless `keep` still shows it (the
/// held photo is the live frame it was taken from).
fn release(img: Arc<RenderImage>, keep: &Option<(Frame, Arc<RenderImage>)>, cx: &mut App) {
    if !keep.as_ref().is_some_and(|(_, k)| Arc::ptr_eq(k, &img)) {
        cx.drop_image(img, None);
    }
}

/// A frame as GPUI draws it: mirrored, and already BGRA.
fn to_image(frame: &Frame) -> Arc<RenderImage> {
    let px = learning_skills_camera::mirrored(frame);
    let buf = image::RgbaImage::from_raw(frame.width, frame.height, px).expect("w × h × 4 bytes");
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

const W: f32 = 720.;

pub fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    let Some(cam) = ws.camera.as_ref() else { return div().into_any_element() };
    let shown = cam.shot.as_ref().or(cam.live.as_ref());
    // The picture's height for the card's width (16:9 until a frame says).
    let h = shown.map_or(W * 9. / 16., |(f, _)| W * f.height as f32 / f.width.max(1) as f32);
    let caption = match &cam.status {
        Status::Starting => "Starting the camera…".to_string(),
        Status::Live { name } if cam.shot.is_some() => format!("{name} · Enter to use, Space to retake"),
        Status::Live { name } => format!("{name} · Space to take the photo"),
        Status::Failed(e) => e.clone(),
    };
    let failed = matches!(cam.status, Status::Failed(_));

    div()
        .absolute()
        .inset_0()
        .bg(color::scrim())
        .flex()
        .items_start()
        .justify_center()
        .pt(px(72.))
        .on_mouse_down(MouseButton::Left, cx.listener(|ws, _, window, cx| ws.close_camera(window, cx)))
        .child(
            crate::design::dialog::surface("camera-card")
                .track_focus(&cam.focus)
                .on_key_down(cx.listener(Workspace::on_camera_key))
                .w(px(W))
                .child(
                    div()
                        .w(px(W))
                        .h(px(h))
                        .bg(gpui::black())
                        .flex()
                        .items_center()
                        .justify_center()
                        .map(|d| match shown {
                            Some((_, image)) => d.child(img(ImageSource::Render(image.clone())).w(px(W)).h(px(h))),
                            None => d.child(
                                div()
                                    .px(px(24.))
                                    .text_size(px(14.))
                                    .text_color(if failed { color::destructive() } else { gpui::white().opacity(0.7) })
                                    .child(caption.clone()),
                            ),
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(14.))
                        .py(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(crate::design::shape::ui_small()))
                                .text_color(color::muted_foreground())
                                .child(if shown.is_some() { caption } else { String::new() }),
                        )
                        .when(cam.shot.is_some(), |d| {
                            d.child(button("camera-retake", "Retake", false, cx.listener(|ws, _, _, cx| ws.camera_retake(cx))))
                                .child(button("camera-use", "Use Photo", true, cx.listener(|ws, _, window, cx| ws.camera_use(window, cx))))
                        })
                        .when(cam.shot.is_none() && cam.live.is_some(), |d| {
                            d.child(shutter(cx.listener(|ws, _, _, cx| ws.camera_snap(cx))))
                        })
                        .child(button("camera-cancel", "Cancel", false, cx.listener(|ws, _, window, cx| ws.close_camera(window, cx)))),
                ),
        )
        .into_any_element()
}

fn button(
    id: &'static str,
    label: &'static str,
    primary: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let kind = if primary { crate::design::button::Kind::Primary } else { crate::design::button::Kind::Secondary };
    crate::design::button::button(id, label, kind, true).when(true, |d| d.on_click(on_click))
}

/// The round shutter button.
fn shutter(on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    div()
        .id("camera-shutter")
        .size(px(34.))
        .rounded_full()
        .border_2()
        .border_color(color::foreground())
        .p(px(3.))
        .cursor_control()
        .on_click(on_click)
        .child(div().size_full().rounded_full().bg(color::foreground()).hover(|s| s.bg(color::muted_foreground())))
}
