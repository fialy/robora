//! macOS `SFSpeechRecognizer` + `AVAudioEngine` backend.
//!
//! The entry points called from `lib.rs` are `request_authorization` and
//! `Backend::start`. Lifetime shape: `Backend` owns the engine, the request,
//! the task, and the two blocks (tap + result handler). Dropping the backend
//! tears everything down in order; the system holds its own retained
//! references to the blocks so the stream flushes cleanly.

use crate::{AuthStatus, SpeechError, Transcript};
use async_channel::Sender;
use block2::RcBlock;
use core::ptr::NonNull;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_avf_audio::{AVAudioEngine, AVAudioPCMBuffer, AVAudioTime};
use objc2_foundation::{NSBundle, NSError, NSLocale, NSString};
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask,
    SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus,
};

const USAGE_KEY: &str = "NSSpeechRecognitionUsageDescription";

/// Whether Info.plist declares the usage description. Calling
/// `SFSpeechRecognizer::requestAuthorization` without it crashes the
/// process, per Apple's docs — so we gate every call on this.
fn is_bundled_for_speech() -> bool {
    unsafe {
        let bundle = NSBundle::mainBundle();
        let key = NSString::from_str(USAGE_KEY);
        bundle.objectForInfoDictionaryKey(&key).is_some()
    }
}

/// Bundled, and speech recognition allowed.
#[cfg_attr(not(lsk_analyzer), allow(dead_code))]
pub fn speech_allowed() -> bool {
    is_bundled_for_speech() && unsafe { SFSpeechRecognizer::authorizationStatus() } == SFSpeechRecognizerAuthorizationStatus::Authorized
}

pub fn request_authorization<F: FnOnce(AuthStatus) + Send + 'static>(cb: F) {
    if !is_bundled_for_speech() {
        std::thread::spawn(move || cb(AuthStatus::Unsupported));
        return;
    }
    // The system calls our block on an Apple-chosen thread, then releases it.
    // Wrap `cb` in an Option so we can take it out on the one call that fires.
    let cb = std::sync::Mutex::new(Some(cb));
    let handler = RcBlock::new(move |status: SFSpeechRecognizerAuthorizationStatus| {
        if let Some(cb) = cb.lock().ok().and_then(|mut g| g.take()) {
            cb(map_status(status));
        }
    });
    unsafe { SFSpeechRecognizer::requestAuthorization(&handler) };
}

fn map_status(s: SFSpeechRecognizerAuthorizationStatus) -> AuthStatus {
    match s {
        SFSpeechRecognizerAuthorizationStatus::NotDetermined => AuthStatus::NotDetermined,
        SFSpeechRecognizerAuthorizationStatus::Denied => AuthStatus::Denied,
        SFSpeechRecognizerAuthorizationStatus::Restricted => AuthStatus::Restricted,
        SFSpeechRecognizerAuthorizationStatus::Authorized => AuthStatus::Authorized,
        _ => AuthStatus::Unsupported,
    }
}

pub struct Backend {
    engine: Retained<AVAudioEngine>,
    request: Retained<SFSpeechAudioBufferRecognitionRequest>,
    task: Option<Retained<SFSpeechRecognitionTask>>,
    // Keep the blocks alive explicitly. The system retains its own copy, so
    // these are mostly for symmetry / debuggability — dropping them is safe.
    _tap_block: RcBlock<dyn Fn(NonNull<AVAudioPCMBuffer>, NonNull<AVAudioTime>)>,
    _result_block: RcBlock<dyn Fn(*mut SFSpeechRecognitionResult, *mut NSError)>,
}

impl Backend {
    /// `on_device`: the audio never leaves this Mac (an error where the
    /// Mac can't recognise `locale` by itself).
    pub fn start(locale: &str, on_device: bool, tx: Sender<Transcript>, level: crate::Level) -> Result<Self, SpeechError> {
        if !is_bundled_for_speech() {
            return Err(SpeechError::Backend(
                "no Info.plist (run `scripts/bundle.sh` once, then launch the .app)".into(),
            ));
        }
        unsafe {
            // First press from a bundled .app sees NotDetermined. Kick off
            // the one-time consent prompt and ask the user to press again
            // once they've granted; the next press hits Authorized.
            let status = SFSpeechRecognizer::authorizationStatus();
            match status {
                SFSpeechRecognizerAuthorizationStatus::Authorized => {}
                SFSpeechRecognizerAuthorizationStatus::NotDetermined => {
                    let _ = tx.send_blocking(Transcript {
                        text: "(granting permission… tap the mic again once prompts are cleared)".into(),
                        is_final: true,
                    });
                    crate::request_authorization(|_| {});
                    return Err(SpeechError::NotAuthorized);
                }
                _ => return Err(SpeechError::NotAuthorized),
            }

            // Recognizer for the given locale (e.g. "en-US"). `initWithLocale:`
            // returns nil on an unsupported language.
            let locale_id = NSString::from_str(locale);
            let locale_ns =
                NSLocale::initWithLocaleIdentifier(NSLocale::alloc(), &locale_id);
            let recognizer = SFSpeechRecognizer::initWithLocale(
                SFSpeechRecognizer::alloc(),
                &locale_ns,
            )
            .ok_or_else(|| SpeechError::UnsupportedLanguage(locale.to_string()))?;
            if !recognizer.isAvailable() {
                return Err(SpeechError::Backend(
                    "recognizer temporarily unavailable (offline?)".into(),
                ));
            }

            // Streaming audio-buffer request. Partials on so the UI can
            // update the input field as words come in.
            let request = SFSpeechAudioBufferRecognitionRequest::new();
            request.setShouldReportPartialResults(true);
            if on_device {
                if !recognizer.supportsOnDeviceRecognition() {
                    return Err(SpeechError::NotOnDevice(locale.to_string()));
                }
                request.setRequiresOnDeviceRecognition(true);
            }

            // Result handler. Fires on the recognizer's queue (main by default);
            // sending to an unbounded async_channel is non-blocking so this is safe.
            let tx_for_result = tx.clone();
            let result_block: RcBlock<dyn Fn(*mut SFSpeechRecognitionResult, *mut NSError)> =
                RcBlock::new(move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                    if !result.is_null() {
                        let r: &SFSpeechRecognitionResult = &*result;
                        let text = r.bestTranscription().formattedString().to_string();
                        let is_final = r.isFinal();
                        let _ = tx_for_result.send_blocking(Transcript { text, is_final });
                    } else if !error.is_null() {
                        let e: &NSError = &*error;
                        let msg = e.localizedDescription().to_string();
                        let _ = tx_for_result.send_blocking(Transcript {
                            text: format!("(recognition error: {msg})"),
                            is_final: true,
                        });
                    }
                });

            // Audio engine + input tap. Order matters: match Apple's
            // SpeakToMe sample — create the task so it's listening, prepare
            // the engine so the input node's format resolves, then install
            // the tap and start.
            let engine = AVAudioEngine::new();
            let input_node = engine.inputNode();

            let task = recognizer
                .recognitionTaskWithRequest_resultHandler(&request, &result_block);

            engine.prepare();
            let format = input_node.outputFormatForBus(0);

            let request_for_tap = request.clone();
            let tap_block: RcBlock<dyn Fn(NonNull<AVAudioPCMBuffer>, NonNull<AVAudioTime>)> =
                RcBlock::new(move |buffer: NonNull<AVAudioPCMBuffer>, _when: NonNull<AVAudioTime>| {
                    let b = buffer.as_ref();
                    // The level for Live's pause: the input node's format is
                    // float samples; channel 0 is enough.
                    let ch = b.floatChannelData();
                    let n = b.frameLength() as usize;
                    if !ch.is_null() && n > 0 {
                        let samples = core::slice::from_raw_parts((*ch).as_ptr(), n);
                        level.set(crate::rms_db(samples));
                    }
                    request_for_tap.appendAudioPCMBuffer(b);
                });
            input_node.installTapOnBus_bufferSize_format_block(
                0,
                1024,
                Some(&format),
                // AVAudioNodeTapBlock = *mut DynBlock<...>. Cast through *const.
                &*tap_block as *const _ as *mut _,
            );

            engine
                .startAndReturnError()
                .map_err(|e| SpeechError::Backend(format!("engine start: {:?}", e)))?;

            Ok(Self {
                engine,
                request,
                task: Some(task),
                _tap_block: tap_block,
                _result_block: result_block,
            })
        }
    }

    /// The audio ends; the recognizer finishes what it heard and sends
    /// the final text (`Recognizer::stop`). The task isn't cancelled.
    pub fn end_audio(&self) {
        unsafe {
            self.engine.stop();
            self.engine.inputNode().removeTapOnBus(0);
            self.request.endAudio();
        }
    }

    /// Stop capture and let the recognizer finalize. Intended as the one
    /// shared shutdown path for both `Recognizer::stop` and `Drop`.
    pub fn shutdown(mut self) {
        unsafe {
            self.engine.stop();
            self.engine.inputNode().removeTapOnBus(0);
            self.request.endAudio();
            if let Some(task) = self.task.take() {
                task.cancel();
            }
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        unsafe {
            self.engine.stop();
            self.engine.inputNode().removeTapOnBus(0);
            self.request.endAudio();
            if let Some(task) = self.task.take() {
                task.cancel();
            }
        }
    }
}

// ---------- AVAudioRecorder + AVAudioPlayer backends ----------

use objc2_avf_audio::{
    AVAudioPlayer, AVAudioRecorder, AVEncoderAudioQualityKey, AVFormatIDKey, AVNumberOfChannelsKey,
    AVSampleRateKey,
};
use objc2_foundation::{NSDictionary, NSMutableDictionary, NSNumber, NSURL};

/// Audio format ID for `kAudioFormatMPEG4AAC`. Not re-exported by
/// objc2-avf-audio so we drop the constant in directly: the ASCII code
/// `'aac '` is `0x61616320`.
const AAC_FORMAT_ID: u32 = 0x6161_6320;

pub struct RecorderBackend {
    recorder: Retained<AVAudioRecorder>,
}

impl RecorderBackend {
    pub fn start(path: &std::path::Path) -> Result<Self, SpeechError> {
        unsafe {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let path_s = path.to_string_lossy().into_owned();
            let url_ns = NSURL::fileURLWithPath(&NSString::from_str(&path_s));

            // Settings dictionary: AAC @ 44.1kHz mono, high quality.
            let format_key = AVFormatIDKey
                .ok_or_else(|| SpeechError::Backend("AVFormatIDKey missing".into()))?;
            let sr_key = AVSampleRateKey
                .ok_or_else(|| SpeechError::Backend("AVSampleRateKey missing".into()))?;
            let ch_key = AVNumberOfChannelsKey
                .ok_or_else(|| SpeechError::Backend("AVNumberOfChannelsKey missing".into()))?;
            let q_key = AVEncoderAudioQualityKey
                .ok_or_else(|| SpeechError::Backend("AVEncoderAudioQualityKey missing".into()))?;

            let format_val = NSNumber::new_u32(AAC_FORMAT_ID);
            let sr_val = NSNumber::new_f64(44_100.0);
            let ch_val = NSNumber::new_u32(1);
            let q_val = NSNumber::new_i64(0x60); // AVAudioQualityHigh

            let settings: Retained<NSMutableDictionary<NSString, objc2::runtime::AnyObject>> =
                NSMutableDictionary::new();
            use objc2::runtime::ProtocolObject;
            settings.setObject_forKey(
                format_val.as_ref() as _,
                ProtocolObject::from_ref::<NSString>(format_key),
            );
            settings.setObject_forKey(
                sr_val.as_ref() as _,
                ProtocolObject::from_ref::<NSString>(sr_key),
            );
            settings.setObject_forKey(
                ch_val.as_ref() as _,
                ProtocolObject::from_ref::<NSString>(ch_key),
            );
            settings.setObject_forKey(
                q_val.as_ref() as _,
                ProtocolObject::from_ref::<NSString>(q_key),
            );

            let settings_ro: &NSDictionary<NSString, objc2::runtime::AnyObject> =
                settings.as_ref();
            let recorder = AVAudioRecorder::initWithURL_settings_error(
                AVAudioRecorder::alloc(),
                &url_ns,
                settings_ro,
            )
            .map_err(|e| SpeechError::Backend(format!("recorder init: {e:?}")))?;
            // For `level`.
            recorder.setMeteringEnabled(true);
            if !recorder.record() {
                return Err(SpeechError::Backend("recorder.record() returned false".into()));
            }
            Ok(Self { recorder })
        }
    }

    pub fn time(&self) -> f32 {
        unsafe { self.recorder.currentTime() as f32 }
    }

    pub fn level(&self) -> f32 {
        unsafe {
            self.recorder.updateMeters();
            self.recorder.averagePowerForChannel(0)
        }
    }

    pub fn stop(self) -> f32 {
        unsafe {
            let duration = self.recorder.currentTime() as f32;
            self.recorder.stop();
            duration
        }
    }
}

pub fn clip_length(path: &std::path::Path) -> Option<f32> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let player = unsafe { AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &url) }.ok()?;
    let s = unsafe { player.duration() } as f32;
    (s.is_finite() && s > 0.).then_some(s)
}

pub fn peaks(path: &std::path::Path, n: usize) -> Option<Vec<f32>> {
    use objc2_avf_audio::AVAudioFile;
    /// Read this many frames at a time.
    const CHUNK: u32 = 32_768;
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    // SAFETY: a file and a buffer of its own format, used on this thread
    // only. `floatChannelData` has a pointer for each channel, each to at
    // least `frameLength` samples, one apart (the processing format is
    // deinterleaved floats), valid while `buffer` is.
    unsafe {
        let file = AVAudioFile::initForReading_error(AVAudioFile::alloc(), &url).ok()?;
        let total = usize::try_from(file.length()).ok().filter(|t| *t > 0)?;
        let format = file.processingFormat();
        let buffer = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &format, CHUNK)?;
        let mut out = vec![0f32; n.max(1)];
        let mut at = 0;
        while at < total {
            if file.readIntoBuffer_error(&buffer).is_err() {
                break;
            }
            let got = buffer.frameLength() as usize;
            let data = buffer.floatChannelData();
            if got == 0 || data.is_null() {
                break;
            }
            for (i, s) in std::slice::from_raw_parts((*data).as_ptr(), got).iter().enumerate() {
                let k = ((at + i) * out.len() / total).min(out.len() - 1);
                out[k] = out[k].max(s.abs().min(1.));
            }
            at += got;
        }
        (at > 0).then_some(out)
    }
}

pub struct PlayerBackend {
    player: Retained<AVAudioPlayer>,
}

impl PlayerBackend {
    pub fn play(path: &std::path::Path, at: f32) -> Result<Self, SpeechError> {
        unsafe {
            let path_s = path.to_string_lossy().into_owned();
            let url_ns = NSURL::fileURLWithPath(&NSString::from_str(&path_s));
            let player =
                AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &url_ns)
                    .map_err(|e| SpeechError::Backend(format!("player init: {e:?}")))?;
            player.setCurrentTime(at as f64);
            if !player.play() {
                return Err(SpeechError::Backend("player.play() returned false".into()));
            }
            Ok(Self { player })
        }
    }

    pub fn time(&self) -> f32 {
        unsafe { self.player.currentTime() as f32 }
    }

    pub fn seek(&self, at: f32) {
        unsafe { self.player.setCurrentTime(at as f64) }
    }

    pub fn playing(&self) -> bool {
        unsafe { self.player.isPlaying() }
    }

    pub fn stop(self) {
        unsafe {
            self.player.stop();
        }
    }
}

/// `SFSpeechRecognizer.supportedLocales`, as tags.
pub(crate) fn supported_locales() -> Vec<String> {
    // SAFETY: a class method with no arguments, returning a set of locales.
    let set = unsafe { SFSpeechRecognizer::supportedLocales() };
    set.iter().map(|l| l.localeIdentifier().to_string().replace('_', "-")).collect()
}
