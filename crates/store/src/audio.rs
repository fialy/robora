//! Recordings: which file a recording block names (ios-recording.md A),
//! and checking that a file really is one (B, not used yet).

/// Not a recording this app takes: an M4A whose sound is AAC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAudio;

/// The longest file name a recording may have, in bytes (most file
/// systems' limit).
const MAX_NAME: usize = 255;

/// The file a recording block's `src` names: a bare name, as recordings
/// are named since the owner's yes (2026-12-22, ios-recording.md A), or
/// an old absolute path's last part, read by that file name. Only a plain
/// `.m4a` name: no folder, not hidden, no `\ :` or control characters, at
/// most 255 bytes. `None`: no recording's name.
pub fn file_name(src: &str) -> Option<&str> {
    // A bare name, or an absolute path; never a relative one with folders.
    if src.contains('/') && !src.starts_with('/') {
        return None;
    }
    let name = src.rsplit('/').next()?;
    let plain = !name.starts_with('.') && !name.chars().any(|c| matches!(c, '\\' | ':') || c.is_control());
    let m4a = name.len() > 4 && name.get(name.len() - 4..).is_some_and(|e| e.eq_ignore_ascii_case(".m4a"));
    (plain && m4a && name.len() <= MAX_NAME).then_some(name)
}

/// A recording's file on this device: `src`'s name (`file_name`) in the
/// `audio` folder, resolved, and only if it's a file there (a link can't
/// lead out). What's opened is this resolved path, the one checked.
pub fn resolve(audio: &std::path::Path, src: &str) -> Option<std::path::PathBuf> {
    let dir = audio.canonicalize().ok()?;
    let real = dir.join(file_name(src)?).canonicalize().ok()?;
    (real.parent() == Some(dir.as_path()) && real.is_file()).then_some(real)
}

/// `bytes` is an M4A recording, as the Mac's recorder writes it
/// (AVAudioRecorder, AAC): an ISO media file whose first box is `ftyp`
/// naming the `M4A ` brand, with one `moov` and an `mdat` at the top
/// level, at least one track, every track sound (`soun`), and every
/// sample entry AAC (`mp4a`). Box sizes are checked against the bytes, so
/// a damaged or made-up file is refused without reading past its end.
/// Only the fixed path moov › trak › mdia › minf › stbl › stsd is read
/// (no recursion). No codec runs.
pub fn check_m4a(bytes: &[u8]) -> Result<(), NotAudio> {
    let top = boxes(bytes)?;
    let Some((b"ftyp", ftyp)) = top.first().map(|(k, b)| (k, *b)) else { return Err(NotAudio) };
    if !brands(ftyp)?.any(|b| b == b"M4A ") {
        return Err(NotAudio);
    }
    if !top.iter().any(|(k, _)| k == b"mdat") {
        return Err(NotAudio);
    }
    let moov = only(&top, b"moov")?;
    let traks: Vec<&[u8]> = boxes(moov)?.into_iter().filter(|(k, _)| k == b"trak").map(|(_, b)| b).collect();
    if traks.is_empty() {
        return Err(NotAudio);
    }
    traks.into_iter().try_for_each(sound_track)
}

/// The most a recording's `moov` may be: its sample tables, about 4 bytes
/// for each 23 ms of AAC, so some 4.5 MB for 7 hours (the 200 MiB cap).
pub const MAX_MOOV: u64 = 16 << 20;
/// The most its `ftyp` may be: a few brands.
const MAX_FTYP: u64 = 4096;

/// `check_m4a` on a file, never holding it: the top-level boxes are read
/// by their headers, the sound (`mdat`) skipped by a seek, and only
/// `ftyp` and `moov` read (at most `MAX_FTYP` and `MAX_MOOV`), then checked
/// as in memory. The same answers as `check_m4a` on the same bytes.
pub fn check_m4a_file<R: std::io::Read + std::io::Seek>(f: &mut R) -> Result<(), NotAudio> {
    use std::io::SeekFrom;
    let len = f.seek(SeekFrom::End(0)).map_err(|_| NotAudio)?;
    let mut at = 0u64;
    let (mut ftyp, mut moov, mut mdat) = (None::<Vec<u8>>, None::<Vec<u8>>, false);
    while at < len {
        f.seek(SeekFrom::Start(at)).map_err(|_| NotAudio)?;
        let mut head = [0u8; 8];
        f.read_exact(&mut head).map_err(|_| NotAudio)?;
        let kind: [u8; 4] = [head[4], head[5], head[6], head[7]];
        let (size, header) = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => (len - at, 8),
            1 => {
                let mut big = [0u8; 8];
                f.read_exact(&mut big).map_err(|_| NotAudio)?;
                (u64::from_be_bytes(big), 16)
            }
            s => (u64::from(s), 8),
        };
        let end = at.checked_add(size).ok_or(NotAudio)?;
        if size < header || end > len {
            return Err(NotAudio);
        }
        if at == 0 && &kind != b"ftyp" {
            return Err(NotAudio);
        }
        let body = size - header;
        let mut read = |cap: u64| -> Result<Vec<u8>, NotAudio> {
            if body > cap {
                return Err(NotAudio);
            }
            let mut b = vec![0u8; body as usize];
            f.read_exact(&mut b).map_err(|_| NotAudio)?;
            Ok(b)
        };
        match &kind {
            b"ftyp" if at == 0 => ftyp = Some(read(MAX_FTYP)?),
            b"moov" if moov.is_some() => return Err(NotAudio),
            b"moov" => moov = Some(read(MAX_MOOV)?),
            b"mdat" => mdat = true,
            _ => {}
        }
        at = end;
    }
    // The boxes the check reads, rebuilt in memory: the sound's header only.
    let mut kept = Vec::new();
    for (kind, body) in [(b"ftyp", &ftyp), (b"moov", &moov)] {
        if let Some(body) = body {
            kept.extend_from_slice(&u32::try_from(body.len() + 8).map_err(|_| NotAudio)?.to_be_bytes());
            kept.extend_from_slice(kind);
            kept.extend_from_slice(body);
        }
    }
    if mdat {
        kept.extend_from_slice(&8u32.to_be_bytes());
        kept.extend_from_slice(b"mdat");
    }
    check_m4a(&kept)
}

/// The brands an `ftyp` names: its major brand, then the compatible ones.
fn brands(ftyp: &[u8]) -> Result<impl Iterator<Item = &[u8]>, NotAudio> {
    if ftyp.len() < 8 || !(ftyp.len() - 8).is_multiple_of(4) {
        return Err(NotAudio);
    }
    Ok(std::iter::once(&ftyp[..4]).chain(ftyp[8..].as_chunks::<4>().0.iter().map(|b| b.as_slice())))
}

/// A track whose handler is sound and whose sample entries are all AAC.
fn sound_track(trak: &[u8]) -> Result<(), NotAudio> {
    let mdia = child(trak, b"mdia")?;
    // A full box: version and flags, pre_defined, then the handler type.
    if child(mdia, b"hdlr")?.get(8..12) != Some(b"soun") {
        return Err(NotAudio);
    }
    let stsd = child(child(child(mdia, b"minf")?, b"stbl")?, b"stsd")?;
    // A full box (version and flags), the entry count, then the entries.
    let count = stsd.get(4..8).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).ok_or(NotAudio)?;
    let entries = boxes(&stsd[8..])?;
    if count == 0 || entries.len() != count as usize || entries.iter().any(|(k, _)| k != b"mp4a") {
        return Err(NotAudio);
    }
    Ok(())
}

/// The one box `kind` among `list`.
fn only<'a>(list: &[MediaBox<'a>], kind: &[u8; 4]) -> Result<&'a [u8], NotAudio> {
    let mut found = list.iter().filter(|(k, _)| k == kind);
    match (found.next(), found.next()) {
        (Some((_, body)), None) => Ok(body),
        _ => Err(NotAudio),
    }
}

/// The one box `kind` in `parent`'s boxes.
fn child<'a>(parent: &'a [u8], kind: &[u8; 4]) -> Result<&'a [u8], NotAudio> {
    only(&boxes(parent)?, kind)
}

/// A box: its four-letter type and its body.
type MediaBox<'a> = ([u8; 4], &'a [u8]);

/// `bytes` read as boxes, end to end: each one's type and body. A size of
/// 0 runs to the end (the last box only); 1 means a 64-bit size follows.
/// Any size that runs past the end, or is shorter than its own header,
/// makes the whole read fail.
fn boxes(bytes: &[u8]) -> Result<Vec<MediaBox<'_>>, NotAudio> {
    let word = |at: usize| bytes.get(at..at + 4).map(|w| [w[0], w[1], w[2], w[3]]).ok_or(NotAudio);
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let size32 = u32::from_be_bytes(word(at)?);
        let kind = word(at + 4)?;
        let (size, header) = match size32 {
            0 => (bytes.len() - at, 8),
            1 => {
                let s = u64::from_be_bytes(bytes.get(at + 8..at + 16).ok_or(NotAudio)?.try_into().map_err(|_| NotAudio)?);
                (usize::try_from(s).map_err(|_| NotAudio)?, 16)
            }
            s => (s as usize, 8),
        };
        let end = at.checked_add(size).ok_or(NotAudio)?;
        if size < header || end > bytes.len() {
            return Err(NotAudio);
        }
        out.push((kind, &bytes[at + header..end]));
        at = end;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
