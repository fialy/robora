//! The M4A check, on a real file (`testdata/tiny.m4a`: a tenth of a
//! second of made-up silence, made by macOS's `afconvert -f m4af -d aac`,
//! as the Mac's recorder writes AAC in M4A) and on files built by hand.

use super::*;

const TINY: &[u8] = include_bytes!("testdata/tiny.m4a");

fn mk_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    b.extend_from_slice(kind);
    b.extend_from_slice(body);
    b
}

fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
    let mut body = major.to_vec();
    body.extend_from_slice(&[0; 4]);
    for c in compatible {
        body.extend_from_slice(*c);
    }
    mk_box(b"ftyp", &body)
}

/// A track whose handler is `handler` and whose one sample entry is `entry`.
fn trak(handler: &[u8; 4], entry: &[u8; 4]) -> Vec<u8> {
    let mut hdlr = vec![0; 8];
    hdlr.extend_from_slice(handler);
    hdlr.extend_from_slice(&[0; 13]);
    let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
    stsd.extend(mk_box(entry, &[0; 28]));
    let stbl = mk_box(b"stbl", &mk_box(b"stsd", &stsd));
    let minf = mk_box(b"minf", &stbl);
    let mut mdia = mk_box(b"hdlr", &hdlr);
    mdia.extend(minf);
    mk_box(b"trak", &mk_box(b"mdia", &mdia))
}

fn file(ftyp: Vec<u8>, traks: &[Vec<u8>]) -> Vec<u8> {
    let mut f = ftyp;
    f.extend(mk_box(b"moov", &traks.concat()));
    f.extend(mk_box(b"mdat", &[0; 16]));
    f
}

#[test]
fn a_real_m4a_with_aac_is_taken() {
    assert_eq!(&TINY[4..12], b"ftypM4A ");
    assert_eq!(check_m4a(TINY), Ok(()));
    assert_eq!(check_m4a(&file(ftyp(b"M4A ", &[b"M4A ", b"mp42", b"isom"]), &[trak(b"soun", b"mp4a")])), Ok(()));
    // The brand among the compatible ones is enough.
    assert_eq!(check_m4a(&file(ftyp(b"mp42", &[b"isom", b"M4A "]), &[trak(b"soun", b"mp4a")])), Ok(()));
}

#[test]
fn anything_else_is_not_a_recording() {
    let not = Err(NotAudio);
    assert_eq!(check_m4a(b""), not);
    assert_eq!(check_m4a(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), not, "a picture");
    // Not an M4A: a QuickTime movie, or an MP4 without the M4A brand.
    assert_eq!(check_m4a(&file(ftyp(b"qt  ", &[b"qt  "]), &[trak(b"soun", b"mp4a")])), not);
    assert_eq!(check_m4a(&file(ftyp(b"isom", &[b"isom", b"mp41"]), &[trak(b"soun", b"mp4a")])), not);
    // Video, alone or beside the sound.
    assert_eq!(check_m4a(&file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"vide", b"avc1")])), not);
    assert_eq!(check_m4a(&file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"soun", b"mp4a"), trak(b"vide", b"avc1")])), not);
    // Sound, but not AAC.
    assert_eq!(check_m4a(&file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"soun", b"alac")])), not);
    // No track, no moov, no mdat.
    assert_eq!(check_m4a(&file(ftyp(b"M4A ", &[b"M4A "]), &[])), not);
    let mut no_mdat = ftyp(b"M4A ", &[b"M4A "]);
    no_mdat.extend(mk_box(b"moov", &trak(b"soun", b"mp4a")));
    assert_eq!(check_m4a(&no_mdat), not);
    // ftyp not first.
    let mut late = mk_box(b"free", &[0; 4]);
    late.extend(file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"soun", b"mp4a")]));
    assert_eq!(check_m4a(&late), not);
}

/// A damaged file never reads out of bounds or loops: cut short anywhere,
/// a box size that lies, a nesting too deep.
#[test]
fn a_damaged_file_is_refused_without_reading_past_it() {
    for cut in [1, 7, 8, 27, 28, 40, 100, TINY.len() / 2, TINY.len() - 1] {
        assert_eq!(check_m4a(&TINY[..cut]), Err(NotAudio), "cut at {cut}");
    }
    let good = file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"soun", b"mp4a")]);
    for size in [0u32, 1, 7, u32::MAX] {
        let mut lie = good.clone();
        let at = lie.len() - 24; // the mdat box
        lie[at..at + 4].copy_from_slice(&size.to_be_bytes());
        // size 0 is "to the end", which is fine for the last box; the rest lie.
        let want = if size == 0 { Ok(()) } else { Err(NotAudio) };
        assert_eq!(check_m4a(&lie), want, "mdat size {size}");
    }
    // A 64-bit size that runs past the end.
    let mut big = ftyp(b"M4A ", &[b"M4A "]);
    big.extend_from_slice(&1u32.to_be_bytes());
    big.extend_from_slice(b"mdat");
    big.extend_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(check_m4a(&big), Err(NotAudio));
    // Boxes nested far deeper than an M4A's: refused (the check reads a
    // fixed path, never recursing).
    let mut deep = mk_box(b"stsd", &[0; 8]);
    for _ in 0..10_000 {
        deep = mk_box(b"trak", &deep);
    }
    assert_eq!(check_m4a(&file(ftyp(b"M4A ", &[b"M4A "]), &[deep])), Err(NotAudio));
}

/// A recording names its file by a bare name inside `audio/` (the owner,
/// 2026-12-22); an old absolute path is read by its file name. Never a
/// file outside `audio/`, a hidden one, or one that isn't `.m4a`.
#[test]
fn a_recordings_file_is_its_bare_name_inside_audio() {
    assert_eq!(file_name("0b6f.m4a"), Some("0b6f.m4a"));
    assert_eq!(file_name("/Users/someone/Library/Application Support/x/audio/0b6f.m4a"), Some("0b6f.m4a"), "an old path");
    assert_eq!(file_name("Recording, 21 Dec.M4A"), Some("Recording, 21 Dec.M4A"));
    for bad in ["", ".m4a", ".hidden.m4a", "a.mp3", "a.m4a.png", "../a.m4a", "sub/a.m4a", "a\\b.m4a", "a:b.m4a", "a\nb.m4a", "/", "/x/", "/x/..", "C:\\a.m4a"] {
        assert_eq!(file_name(bad), None, "{bad:?}");
    }
    assert_eq!(file_name(&format!("{}.m4a", "a".repeat(252))), None, "over 255 bytes");

    let dir = std::env::temp_dir().join(format!("lsa-audio-{}-{}", std::process::id(), crate::now_ms()));
    let audio = dir.join("audio");
    std::fs::create_dir_all(&audio).unwrap();
    std::fs::write(audio.join("here.m4a"), TINY).unwrap();
    std::fs::write(dir.join("outside.m4a"), TINY).unwrap();
    let here = audio.join("here.m4a").canonicalize().unwrap();
    assert_eq!(resolve(&audio, "here.m4a"), Some(here.clone()));
    assert_eq!(resolve(&audio, "/some/other/mac/audio/here.m4a"), Some(here.clone()), "an old path, by its file name");
    assert_eq!(resolve(&audio, dir.join("outside.m4a").to_str().unwrap()), None, "only what's in audio/");
    assert_eq!(resolve(&audio, "missing.m4a"), None);
    std::fs::create_dir(audio.join("dir.m4a")).unwrap();
    assert_eq!(resolve(&audio, "dir.m4a"), None, "a folder isn't a recording");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("outside.m4a"), audio.join("link.m4a")).unwrap();
        assert_eq!(resolve(&audio, "link.m4a"), None, "a link can't lead out of audio/");
    }
    assert_eq!(resolve(&dir.join("no-such-dir"), "here.m4a"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file `head` bytes long and then zeros up to `total`, as a long
/// recording's would be, never held: what's read of it is counted.
struct Long {
    head: Vec<u8>,
    total: u64,
    at: u64,
    read: std::cell::Cell<u64>,
}

impl std::io::Read for Long {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = (self.total.saturating_sub(self.at)).min(buf.len() as u64) as usize;
        for (i, b) in buf[..n].iter_mut().enumerate() {
            *b = self.head.get(self.at as usize + i).copied().unwrap_or(0);
        }
        self.at += n as u64;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

impl std::io::Seek for Long {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.at = match to {
            std::io::SeekFrom::Start(n) => n,
            std::io::SeekFrom::Current(d) => self.at.checked_add_signed(d).ok_or(std::io::ErrorKind::InvalidInput)?,
            std::io::SeekFrom::End(d) => self.total.checked_add_signed(d).ok_or(std::io::ErrorKind::InvalidInput)?,
        };
        Ok(self.at)
    }
}

fn check_file(bytes: &[u8]) -> Result<(), NotAudio> {
    check_m4a_file(&mut std::io::Cursor::new(bytes))
}

/// Read from a file, a recording is checked as in memory: every case
/// above gives the same answer.
#[test]
fn a_recording_on_disk_is_checked_as_in_memory() {
    let good = file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"soun", b"mp4a")]);
    let mut late = mk_box(b"free", &[0; 4]);
    late.extend(good.clone());
    let mut no_mdat = ftyp(b"M4A ", &[b"M4A "]);
    no_mdat.extend(mk_box(b"moov", &trak(b"soun", b"mp4a")));
    let mut two_moov = good.clone();
    two_moov.extend(mk_box(b"moov", &trak(b"soun", b"mp4a")));
    let mut cases: Vec<Vec<u8>> = vec![
        TINY.to_vec(),
        good.clone(),
        late,
        no_mdat,
        two_moov,
        Vec::new(),
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(),
        file(ftyp(b"qt  ", &[b"qt  "]), &[trak(b"soun", b"mp4a")]),
        file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"vide", b"avc1")]),
        file(ftyp(b"M4A ", &[b"M4A "]), &[trak(b"soun", b"alac")]),
        file(ftyp(b"M4A ", &[b"M4A "]), &[]),
    ];
    cases.extend([1, 7, 8, 27, 28, 40, 100, TINY.len() / 2, TINY.len() - 1].map(|cut| TINY[..cut].to_vec()));
    for size in [0u32, 1, 7, u32::MAX] {
        let mut lie = good.clone();
        let at = lie.len() - 24;
        lie[at..at + 4].copy_from_slice(&size.to_be_bytes());
        cases.push(lie);
    }
    let mut big = ftyp(b"M4A ", &[b"M4A "]);
    big.extend_from_slice(&1u32.to_be_bytes());
    big.extend_from_slice(b"mdat");
    big.extend_from_slice(&u64::MAX.to_be_bytes());
    cases.push(big);
    for (i, c) in cases.iter().enumerate() {
        assert_eq!(check_file(c), check_m4a(c), "case {i}");
    }
    assert_eq!(check_file(TINY), Ok(()));
}

/// A 200 MiB recording is checked by reading its small boxes only, the
/// sound skipped by its header; a `moov` over its cap is refused unread.
#[test]
fn a_long_recording_is_checked_without_reading_its_sound() {
    let mut head = ftyp(b"M4A ", &[b"M4A "]);
    head.extend(mk_box(b"moov", &trak(b"soun", b"mp4a")));
    let sound = 200u64 << 20;
    head.extend_from_slice(&((sound + 8) as u32).to_be_bytes());
    head.extend_from_slice(b"mdat");
    let total = head.len() as u64 + sound;
    let mut long = Long { head: head.clone(), total, at: 0, read: Default::default() };
    assert_eq!(check_m4a_file(&mut long), Ok(()));
    assert!(long.read.get() < 4096, "read {} bytes", long.read.get());
    // The sound first, then a moov bigger than any recording's: refused,
    // its body not read.
    let mut head = ftyp(b"M4A ", &[b"M4A "]);
    head.extend(mk_box(b"mdat", &[0; 16]));
    head.extend_from_slice(&((MAX_MOOV + 9) as u32).to_be_bytes());
    head.extend_from_slice(b"moov");
    let mut long = Long { total: head.len() as u64 + MAX_MOOV + 1, head, at: 0, read: Default::default() };
    assert_eq!(check_m4a_file(&mut long), Err(NotAudio));
    assert!(long.read.get() < 4096, "read {} bytes", long.read.get());
}
