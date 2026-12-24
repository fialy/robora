# camera (`learning_skills_camera`)

The camera, for taking a picture into a note. **macOS only** (AVFoundation); elsewhere `Camera::start` reports `CameraError::Unsupported`.

**Never depends on:** any other crate of ours.

**Main types and functions**

- `Camera::start(events)`: opens the default camera on a thread of its own. Dropping the `Camera` stops it.
- `Event`: `Started`, then a `Frame` per video frame, or `Failed`.
- `Frame`: one picture from the camera.
- `encode_jpeg`, `mirrored`: a frame as a JPEG, and flipped as a mirror shows it.

The app must run as a `.app` whose Info.plist has `NSCameraUsageDescription` (`scripts/bundle.sh` writes one); without it macOS kills the program at the first camera access.

**Tests**

```sh
cargo test -p learning_skills_camera
```

The tests use made-up frames; they do not open the camera.
