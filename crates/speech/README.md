# speech (`learning_skills_speech`)

Dictation with Apple's speech recognition, and with it recording, playing a recording and speaking a text aloud. **macOS only**; on other systems every entry point returns `SpeechError::Unsupported`.

**Never depends on:** any other crate of ours.

**Main types and functions**

- `Recognizer::start(locale, on_device)`: dictation; the words arrive as `Transcript`s on a channel.
- `Recorder`, `Player`: recording into a file and playing one.
- `Speaker`: speaking a text aloud.
- `request_authorization`: asks macOS for the microphone and speech permissions.

`build.rs` compiles `swift/Analyzer.swift` (Apple's newer SpeechAnalyzer) with `swiftc`. If `swiftc` is missing or fails, the crate builds without it and says so in a warning.

The app must run as a `.app` whose Info.plist has `NSMicrophoneUsageDescription` and `NSSpeechRecognitionUsageDescription` (`scripts/bundle.sh`).

**Tests**

```sh
cargo test -p learning_skills_speech
scripts/test-speech-fallback.sh      # builds and tests it with and without swiftc
```
