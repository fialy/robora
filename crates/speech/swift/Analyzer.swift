// SpeechAnalyzer (macOS 26+), for crates/speech: three things behind C
// functions, each answering through a callback, never blocking the caller.
//
// - lsk_analyzer_status: is the language's on-device model installed?
// - lsk_analyzer_start / _stop / _release: listen to the mic, in that
//   language, as SFSpeechRecognizer did (running text, then one final).
// - lsk_model_download / _cancel / _release: download the model, with its
//   progress, only when the app asks (the person said Download).
//
// Every session's callback is called with an end (kind 1 or 2) exactly
// once and nothing after it: the Rust side frees its context then.
// Built by build.rs with swiftc; without it, the app uses SFSpeechRecognizer.

import AVFoundation
import Foundation
import Speech

public typealias LskStatusCb = @convention(c) (UnsafeMutableRawPointer?, Int32) -> Void
/// kind: 0 running text, 1 the final text (the end), 2 an error (the end).
public typealias LskTextCb = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?, Int32) -> Void
/// state: 0 running, 1 done (the end), 2 failed (the end), 3 cancelled (the end).
public typealias LskProgressCb = @convention(c) (UnsafeMutableRawPointer?, Double, Int32, UnsafePointer<CChar>?) -> Void

struct LskError: Error, CustomStringConvertible {
    let description: String
}

@available(macOS 26, *)
func lskTranscriber(_ id: String) async throws -> SpeechTranscriber {
    guard let loc = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: id)) else {
        throw LskError(description: "no on-device model for \(id)")
    }
    return SpeechTranscriber(locale: loc, transcriptionOptions: [], reportingOptions: [.volatileResults], attributeOptions: [])
}

/// 0 not available (older macOS, or no model for the language), 1 can be
/// downloaded, 2 downloading, 3 installed.
@_cdecl("lsk_analyzer_status")
public func lsk_analyzer_status(_ locale: UnsafePointer<CChar>, _ ctx: UnsafeMutableRawPointer?, _ cb: LskStatusCb) {
    let id = String(cString: locale)
    guard #available(macOS 26, *) else {
        cb(ctx, 0)
        return
    }
    let box = Ctx(ctx)
    Task.detached {
        var answer: Int32 = 0
        if let t = try? await lskTranscriber(id) {
            switch await AssetInventory.status(forModules: [t]) {
            case .unsupported: answer = 0
            case .supported: answer = 1
            case .downloading: answer = 2
            case .installed: answer = 3
            @unknown default: answer = 0
            }
        }
        cb(box.ptr, answer)
    }
}

/// The Rust context, carried across tasks.
final class Ctx: @unchecked Sendable {
    let ptr: UnsafeMutableRawPointer?
    init(_ ptr: UnsafeMutableRawPointer?) { self.ptr = ptr }
}

// ---------- listening ----------

final class LskSession: @unchecked Sendable {
    let ctx: Ctx
    let cb: LskTextCb
    let engine = AVAudioEngine()
    let lock = NSLock()
    /// Ends the audio stream (its type is macOS 26's).
    var endStream: (() -> Void)?
    var finish: (@Sendable () async -> Void)?
    var stopped = false
    var ended = false
    var tapped = false
    /// The mic's loudness over its last buffer, in dB; NaN before any.
    var levelDb: Float = .nan

    init(_ ctx: UnsafeMutableRawPointer?, _ cb: @escaping LskTextCb) {
        self.ctx = Ctx(ctx)
        self.cb = cb
    }

    func send(_ text: String, _ kind: Int32) {
        lock.lock()
        if ended {
            lock.unlock()
            return
        }
        if kind != 0 { ended = true }
        lock.unlock()
        text.withCString { cb(ctx.ptr, $0, kind) }
    }

    /// The buffer's RMS in dB (as `rms_db` in Rust), for Live's pause.
    func noteLevel(_ buf: AVAudioPCMBuffer) {
        guard let d = buf.floatChannelData?[0], buf.frameLength > 0 else { return }
        var sum: Float = 0
        for i in 0..<Int(buf.frameLength) { sum += d[i] * d[i] }
        let db = max(10 * log10(max(sum / Float(buf.frameLength), 1e-14)), -140)
        lock.lock()
        levelDb = db
        lock.unlock()
    }

    func level() -> Float {
        lock.lock()
        defer { lock.unlock() }
        return levelDb
    }

    func stopAudio() {
        lock.lock()
        let wasTapped = tapped
        tapped = false
        let end = endStream
        endStream = nil
        lock.unlock()
        if wasTapped {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
        }
        end?()
    }

    /// The stream is open: false when stopped already.
    func ready(end: @escaping () -> Void, finish: @escaping @Sendable () async -> Void) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        endStream = end
        tapped = true
        self.finish = finish
        return !stopped
    }

    func stop() {
        lock.lock()
        if stopped {
            lock.unlock()
            return
        }
        stopped = true
        let f = finish
        lock.unlock()
        stopAudio()
        if let f {
            Task.detached { await f() }
        }
    }

    @available(macOS 26, *)
    func run(_ id: String) async {
        do {
            let t = try await lskTranscriber(id)
            let analyzer = SpeechAnalyzer(modules: [t])
            let natural = engine.inputNode.outputFormat(forBus: 0)
            guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [t], considering: natural) else {
                throw LskError(description: "no audio format for the model")
            }
            try await analyzer.prepareToAnalyze(in: format)
            let (stream, cont) = AsyncStream<AnalyzerInput>.makeStream()
            let converter = natural == format ? nil : AVAudioConverter(from: natural, to: format)
            engine.inputNode.installTap(onBus: 0, bufferSize: 4096, format: natural) { buf, _ in
                self.noteLevel(buf)
                guard let converter else {
                    cont.yield(AnalyzerInput(buffer: buf))
                    return
                }
                let cap = AVAudioFrameCount(Double(buf.frameLength) * format.sampleRate / natural.sampleRate) + 32
                guard let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: cap) else { return }
                var fed = false
                var err: NSError?
                converter.convert(to: out, error: &err) { _, status in
                    if fed {
                        status.pointee = .noDataNow
                        return nil
                    }
                    fed = true
                    status.pointee = .haveData
                    return buf
                }
                if err == nil, out.frameLength > 0 { cont.yield(AnalyzerInput(buffer: out)) }
            }
            if !ready(end: { cont.finish() }, finish: { try? await analyzer.finalizeAndFinishThroughEndOfInput() }) {
                stopAudio()
                await analyzer.cancelAndFinishNow()
                send("", 1)
                return
            }
            engine.prepare()
            try engine.start()
            try await analyzer.start(inputSequence: stream)
            var done = ""
            var volatile = ""
            for try await r in t.results {
                let text = String(r.text.characters)
                if r.isFinal {
                    done += text
                    volatile = ""
                } else {
                    volatile = text
                }
                send((done + volatile).trimmingCharacters(in: .whitespaces), 0)
            }
            stopAudio()
            send((done + volatile).trimmingCharacters(in: .whitespaces), 1)
        } catch {
            stopAudio()
            send("(recognition error: \(error))", 2)
        }
    }
}

/// Start listening in `locale`; nil before macOS 26 (nothing is called).
@_cdecl("lsk_analyzer_start")
public func lsk_analyzer_start(_ locale: UnsafePointer<CChar>, _ ctx: UnsafeMutableRawPointer?, _ cb: LskTextCb) -> UnsafeMutableRawPointer? {
    guard #available(macOS 26, *) else { return nil }
    let id = String(cString: locale)
    let s = LskSession(ctx, cb)
    Task.detached { await s.run(id) }
    return Unmanaged.passRetained(s).toOpaque()
}

/// Stop the audio; the last words still come, then the final text.
@_cdecl("lsk_analyzer_stop")
public func lsk_analyzer_stop(_ h: UnsafeMutableRawPointer) {
    Unmanaged<LskSession>.fromOpaque(h).takeUnretainedValue().stop()
}

/// The mic's loudness now, in dB; NaN when not known yet.
@_cdecl("lsk_analyzer_level")
public func lsk_analyzer_level(_ h: UnsafeMutableRawPointer) -> Float {
    Unmanaged<LskSession>.fromOpaque(h).takeUnretainedValue().level()
}

/// Stop, and let go of the handle (the session ends on its own).
@_cdecl("lsk_analyzer_release")
public func lsk_analyzer_release(_ h: UnsafeMutableRawPointer) {
    let s = Unmanaged<LskSession>.fromOpaque(h).takeRetainedValue()
    s.stop()
}

// ---------- the model's download ----------

final class LskDownload: @unchecked Sendable {
    let ctx: Ctx
    let cb: LskProgressCb
    let lock = NSLock()
    var ended = false
    var cancelled = false
    var task: Task<Void, Never>?
    var progress: Progress?

    init(_ ctx: UnsafeMutableRawPointer?, _ cb: @escaping LskProgressCb) {
        self.ctx = Ctx(ctx)
        self.cb = cb
    }

    func send(_ fraction: Double, _ state: Int32, _ why: String = "") {
        lock.lock()
        if ended {
            lock.unlock()
            return
        }
        if state != 0 { ended = true }
        lock.unlock()
        why.withCString { cb(ctx.ptr, fraction, state, $0) }
    }

    /// Its progress, to cancel: false when cancelled already.
    func watching(_ p: Progress) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        progress = p
        return !cancelled
    }

    func wasCancelled() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return cancelled
    }

    func cancel() {
        lock.lock()
        cancelled = true
        let p = progress
        let t = task
        lock.unlock()
        p?.cancel()
        t?.cancel()
    }

    @available(macOS 26, *)
    func run(_ id: String) async {
        do {
            let t = try await lskTranscriber(id)
            guard let request = try await AssetInventory.assetInstallationRequest(supporting: [t]) else {
                send(1, 1)  // installed already
                return
            }
            if !watching(request.progress) {
                send(0, 3)
                return
            }
            let watch = Task.detached { [weak self] in
                while !Task.isCancelled {
                    self?.send(request.progress.fractionCompleted, 0)
                    try? await Task.sleep(nanoseconds: 250_000_000)
                }
            }
            defer { watch.cancel() }
            try await request.downloadAndInstall()
            send(1, wasCancelled() ? 3 : 1)
        } catch {
            send(0, wasCancelled() || error is CancellationError ? 3 : 2, "\(error)")
        }
    }
}

/// Download the model for `locale`; nil before macOS 26.
@_cdecl("lsk_model_download")
public func lsk_model_download(_ locale: UnsafePointer<CChar>, _ ctx: UnsafeMutableRawPointer?, _ cb: LskProgressCb) -> UnsafeMutableRawPointer? {
    guard #available(macOS 26, *) else { return nil }
    let id = String(cString: locale)
    let d = LskDownload(ctx, cb)
    let task = Task.detached { await d.run(id) }
    d.lock.lock()
    d.task = task
    d.lock.unlock()
    return Unmanaged.passRetained(d).toOpaque()
}

@_cdecl("lsk_model_cancel")
public func lsk_model_cancel(_ h: UnsafeMutableRawPointer) {
    Unmanaged<LskDownload>.fromOpaque(h).takeUnretainedValue().cancel()
}

/// Let go of the handle; the download goes on unless cancelled.
@_cdecl("lsk_model_release")
public func lsk_model_release(_ h: UnsafeMutableRawPointer) {
    _ = Unmanaged<LskDownload>.fromOpaque(h).takeRetainedValue()
}
