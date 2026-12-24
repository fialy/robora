//! AVFoundation backend: `AVCaptureSession` with the default video device
//! in, an `AVCaptureVideoDataOutput` out, and a delegate object that copies
//! each frame (BGRA) into an `Event::Frame`.
//!
//! Everything Objective-C lives on one thread of ours: it sets the session
//! up, then waits for the `Backend` to drop, then stops the session. Frames
//! arrive on a serial dispatch queue of AVFoundation's.

use crate::{CameraError, Event, Frame};
use async_channel::Sender;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureOutput, AVCaptureSession, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaTypeVideo,
};
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSBundle, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};
use std::sync::Arc;
use std::sync::mpsc;

const USAGE_KEY: &str = "NSCameraUsageDescription";

/// Without the usage key in Info.plist, macOS kills the process on the
/// first camera access: every path checks this first.
fn has_usage_key() -> bool {
    let key = NSString::from_str(USAGE_KEY);
    NSBundle::mainBundle().objectForInfoDictionaryKey(&key).is_some()
}

pub struct Backend {
    /// Dropped (closed) to stop: the camera thread is waiting on it.
    _stop: mpsc::Sender<()>,
}

impl Backend {
    pub fn start(events: Sender<Event>) -> Self {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("camera".into())
            .spawn(move || run(events, stop_rx))
            .expect("spawn camera thread");
        Self { _stop: stop_tx }
    }
}

fn run(events: Sender<Event>, stop: mpsc::Receiver<()>) {
    match open(events.clone()) {
        Ok(s) => {
            // Blocking: frames may already fill the channel, and this one
            // mustn't be dropped like a frame.
            let _ = events.send_blocking(Event::Started { name: s.name.clone() });
            // Until the Backend drops (its sender closes the channel).
            let _ = stop.recv();
            unsafe {
                s.session.stopRunning();
                s.output.setSampleBufferDelegate_queue(None, None);
            }
        }
        Err(e) => {
            // `send_blocking`: a failure must not be dropped like a frame.
            let _ = events.send_blocking(Event::Failed(e));
        }
    }
}

struct Session {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureVideoDataOutput>,
    name: String,
    // The output holds its delegate weakly: keep it alive here.
    _delegate: Retained<Delegate>,
    _queue: dispatch2::DispatchRetained<DispatchQueue>,
}

fn open(events: Sender<Event>) -> Result<Session, CameraError> {
    if !has_usage_key() {
        return Err(CameraError::NoUsageKey);
    }
    let video = unsafe { AVMediaTypeVideo }.ok_or(CameraError::Unsupported)?;
    authorize(video)?;

    unsafe {
        let device = AVCaptureDevice::defaultDeviceWithMediaType(video).ok_or(CameraError::NoCamera)?;
        let name = device.localizedName().to_string();
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
            .map_err(|e| CameraError::Backend(e.localizedDescription().to_string()))?;

        let session = AVCaptureSession::new();
        session.beginConfiguration();
        if !session.canAddInput(&input) {
            return Err(CameraError::Backend("the camera can't be used as input".into()));
        }
        session.addInput(&input);
        // The camera's own size (the default preset, High): a MacBook's is
        // 1080p only. Each frame is prepared off the UI thread.

        let output = AVCaptureVideoDataOutput::new();
        // BGRA, so a frame is ready to draw without converting.
        let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
        let bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[&*bgra as &AnyObject]);
        output.setVideoSettings(Some(&settings));
        output.setAlwaysDiscardsLateVideoFrames(true);

        let delegate = Delegate::new(events);
        let queue = DispatchQueue::new("learning-skills-app.camera", DispatchQueueAttr::SERIAL);
        output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));
        if !session.canAddOutput(&output) {
            return Err(CameraError::Backend("no video output".into()));
        }
        session.addOutput(&output);
        session.commitConfiguration();
        // Blocks until running (or failed): we're on our own thread.
        session.startRunning();
        if !session.isRunning() {
            return Err(CameraError::Backend("the camera didn't start (in use elsewhere?)".into()));
        }
        Ok(Session { session, output, name, _delegate: delegate, _queue: queue })
    }
}

/// Camera access, asking the first time and waiting for the answer.
fn authorize(video: &objc2_av_foundation::AVMediaType) -> Result<(), CameraError> {
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => Ok(()),
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = mpsc::channel();
            let handler = block2::RcBlock::new(move |granted: Bool| {
                let _ = tx.send(granted.as_bool());
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &handler) };
            if rx.recv().unwrap_or(false) { Ok(()) } else { Err(CameraError::NotAuthorized) }
        }
        _ => Err(CameraError::NotAuthorized),
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "LearningSkillsCameraDelegate"]
    #[ivars = Sender<Event>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Delegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &AVCaptureOutput, sample: &CMSampleBuffer, _connection: &AVCaptureConnection) {
            if let Some(frame) = copy_frame(sample) {
                // Full channel: the UI hasn't drawn the last one yet, skip.
                let _ = self.ivars().try_send(Event::Frame(frame));
            }
        }
    }
);

impl Delegate {
    fn new(events: Sender<Event>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(events);
        unsafe { msg_send![super(this), init] }
    }
}

/// The sample's pixels, packed BGRA. `None` if it isn't BGRA video.
fn copy_frame(sample: &CMSampleBuffer) -> Option<Frame> {
    let pb = unsafe { sample.image_buffer() }?;
    if CVPixelBufferGetPixelFormatType(&pb) != kCVPixelFormatType_32BGRA {
        return None;
    }
    unsafe { CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags::ReadOnly) };
    let (w, h) = (CVPixelBufferGetWidth(&pb), CVPixelBufferGetHeight(&pb));
    let stride = CVPixelBufferGetBytesPerRow(&pb);
    let base = CVPixelBufferGetBaseAddress(&pb) as *const u8;
    let frame = (!base.is_null() && stride >= w * 4).then(|| {
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            // SAFETY: locked; each row is `stride` bytes of which the
            // first `w * 4` are pixels.
            let row = unsafe { std::slice::from_raw_parts(base.add(y * stride), w * 4) };
            bgra.extend_from_slice(row);
        }
        Frame { width: w as u32, height: h as u32, bgra: Arc::new(bgra) }
    });
    unsafe { CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags::ReadOnly) };
    frame
}
