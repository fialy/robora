//! Pictures scaled down once, kept on disk: `assets/.thumbs/<key>.png`,
//! the key a hash of the source's path, its change time and the width. A
//! picture shown again (after a restart too) loads that small file
//! instead of decoding the full one. Next to each thumbnail a `<key>.src`
//! names its source, so `--clean-thumbs` can drop the ones whose picture
//! is gone or changed. Past `MAX_TOTAL` the least recently used go.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The folder, inside the library's `assets/`.
pub const DIR: &str = ".thumbs";

/// The most thumbnails may take on disk; past it, the oldest go.
pub const MAX_TOTAL: u64 = 500 * 1024 * 1024;

/// The widths (device pixels) pictures are decoded at: a width shown is
/// rounded up to one, so resizing the window makes a new one only now and
/// then. Past the last, steps of `STEP_ABOVE`.
pub const STEPS: &[u32] = &[400, 800, 1200, 1600, 2400, 3200];
const STEP_ABOVE: u32 = 800;

/// The library's thumbnail folder.
pub fn dir() -> PathBuf {
    crate::persistence::assets_dir().join(DIR)
}

/// `px` device pixels, rounded up to a step (0: not known yet).
pub fn step(px: u32) -> u32 {
    if px == 0 {
        return 0;
    }
    match STEPS.iter().find(|&&s| s >= px) {
        Some(&s) => s,
        None => px.div_ceil(STEP_ABOVE) * STEP_ABOVE,
    }
}

fn nanos(t: SystemTime) -> u128 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// The thumbnail's name for `src` changed at `modified`, `width` wide.
pub fn key(src: &Path, modified: SystemTime, width: u32) -> String {
    // FNV-1a, 64 bits: stable across runs and builds (std's hasher isn't).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    eat(src.as_os_str().as_encoded_bytes());
    eat(&nanos(modified).to_le_bytes());
    eat(&width.to_le_bytes());
    format!("{h:016x}")
}

pub fn path_in(dir: &Path, src: &Path, modified: SystemTime, width: u32) -> PathBuf {
    dir.join(format!("{}.png", key(src, modified, width)))
}

/// A thumbnail, if there is one (and it reads). Using it marks it as just
/// used, for `prune`.
pub fn load(thumb: &Path) -> Option<image::RgbaImage> {
    let img = image::ImageReader::open(thumb).ok()?.with_guessed_format().ok()?.decode().ok()?;
    if let Ok(f) = std::fs::File::options().write(true).open(thumb) {
        let _ = f.set_modified(SystemTime::now());
    }
    Some(img.into_rgba8())
}

/// Write the thumbnail of `src` (changed at `modified`) at `width`, then
/// keep the folder under `max` bytes. Written to a temporary name first,
/// so a half-written file is never read.
pub fn store(dir: &Path, src: &Path, modified: SystemTime, width: u32, img: &image::RgbaImage, max: u64) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let k = key(src, modified, width);
    let out = dir.join(format!("{k}.png"));
    let tmp = dir.join(format!("{k}.png.tmp"));
    {
        let f = io::BufWriter::new(std::fs::File::create(&tmp)?);
        let enc = image::codecs::png::PngEncoder::new_with_quality(
            f,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Adaptive,
        );
        image::ImageEncoder::write_image(enc, img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
            .map_err(io::Error::other)?;
    }
    std::fs::rename(&tmp, &out)?;
    std::fs::write(dir.join(format!("{k}.src")), format!("{}\n{}\n", src.display(), nanos(modified)))?;
    prune(dir, max);
    Ok(out)
}

/// The thumbnails in `dir`: path, size, last used.
fn listing(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect()
}

fn remove(thumb: &Path) {
    let _ = std::fs::remove_file(thumb);
    let _ = std::fs::remove_file(thumb.with_extension("src"));
}

/// Over `max` bytes: the least recently used go until it fits. How many
/// went.
pub fn prune(dir: &Path, max: u64) -> usize {
    let mut all = listing(dir);
    let mut total: u64 = all.iter().map(|t| t.1).sum();
    if total <= max {
        return 0;
    }
    all.sort_by_key(|t| t.2);
    let mut n = 0;
    for (p, size, _) in all {
        if total <= max {
            break;
        }
        remove(&p);
        total = total.saturating_sub(size);
        n += 1;
    }
    n
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleaned {
    pub removed: usize,
    pub kept: usize,
    pub freed: u64,
}

/// `--clean-thumbs`: drop the thumbnails whose picture is gone or has
/// changed since (they'd never be used again), and leftovers of an
/// interrupted write. With `dry_run`, only counts.
pub fn clean(dir: &Path, dry_run: bool) -> Cleaned {
    let mut c = Cleaned::default();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.to_string_lossy();
            let orphan_src = p.extension().is_some_and(|x| x == "src") && !p.with_extension("png").exists();
            if name.ends_with(".tmp") || orphan_src {
                c.freed += e.metadata().map_or(0, |m| m.len());
                if !dry_run {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
    for (p, size, _) in listing(dir) {
        let source = std::fs::read_to_string(p.with_extension("src")).ok();
        let live = source.as_deref().and_then(|s| {
            let mut lines = s.lines();
            let src = PathBuf::from(lines.next()?);
            let at: u128 = lines.next()?.parse().ok()?;
            let now = std::fs::metadata(&src).ok()?.modified().ok()?;
            Some(nanos(now) == at)
        });
        if live == Some(true) {
            c.kept += 1;
        } else {
            if !dry_run {
                remove(&p);
            }
            c.removed += 1;
            c.freed += size;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lsa-thumbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn picture(w: u32, h: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255]))
    }

    #[test]
    fn widths_round_up_to_steps() {
        assert_eq!(step(0), 0);
        assert_eq!(step(1), 400);
        assert_eq!(step(400), 400);
        assert_eq!(step(401), 800);
        assert_eq!(step(1100), 1200);
        assert_eq!(step(1500), 1600);
        assert_eq!(step(2000), 2400);
        assert_eq!(step(3200), 3200);
        assert_eq!(step(3201), 4000);
        // a window dragged wider a little at a time: few versions
        let made: std::collections::BTreeSet<u32> = (1000..2000).map(step).collect();
        assert_eq!(made.into_iter().collect::<Vec<_>>(), [1200, 1600, 2400]);
    }

    #[test]
    fn keys_change_with_the_file_time_and_width() {
        let p = Path::new("/a/b.png");
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(key(p, t, 800), key(p, t, 800), "stable");
        assert_ne!(key(p, t, 800), key(p, t, 1200));
        assert_ne!(key(p, t, 800), key(p, t + Duration::from_nanos(1), 800));
        assert_ne!(key(p, t, 800), key(Path::new("/a/c.png"), t, 800));
    }

    #[test]
    fn a_thumbnail_is_written_then_used() {
        let d = temp("use");
        let src = d.join("pic.png");
        picture(40, 20).save(&src).unwrap();
        let t = std::fs::metadata(&src).unwrap().modified().unwrap();
        let thumb = path_in(&d.join(DIR), &src, t, 400);
        assert!(load(&thumb).is_none(), "none yet");
        let small = picture(20, 10);
        let written = store(&d.join(DIR), &src, t, 400, &small, MAX_TOTAL).unwrap();
        assert_eq!(written, thumb);
        let back = load(&thumb).expect("used the second time");
        assert_eq!(back.dimensions(), (20, 10));
        assert_eq!(back.as_raw(), small.as_raw(), "lossless");
        assert!(thumb.with_extension("src").exists());
        assert_eq!(std::fs::read_dir(d.join(DIR)).unwrap().count(), 2, "no temporary file left");
    }

    #[test]
    fn a_changed_file_gets_a_new_thumbnail_and_clean_drops_the_old() {
        let d = temp("changed");
        let td = d.join(DIR);
        let src = d.join("pic.png");
        picture(40, 20).save(&src).unwrap();
        let t1 = std::fs::metadata(&src).unwrap().modified().unwrap();
        store(&td, &src, t1, 400, &picture(20, 10), MAX_TOTAL).unwrap();
        // the file changes: a new time, so a new name
        let t2 = t1 + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&src).unwrap().set_modified(t2).unwrap();
        let t2 = std::fs::metadata(&src).unwrap().modified().unwrap();
        let new = path_in(&td, &src, t2, 400);
        assert_ne!(new, path_in(&td, &src, t1, 400));
        assert!(load(&new).is_none(), "the old one isn't used");
        store(&td, &src, t2, 400, &picture(20, 10), MAX_TOTAL).unwrap();
        // a picture that's gone
        let gone = d.join("gone.png");
        store(&td, &gone, t1, 800, &picture(8, 4), MAX_TOTAL).unwrap();
        std::fs::write(td.join("x.png.tmp"), b"half").unwrap();
        let dry = clean(&td, true);
        assert_eq!((dry.removed, dry.kept), (2, 1));
        assert_eq!(std::fs::read_dir(&td).unwrap().count(), 7, "a dry run removes nothing");
        let c = clean(&td, false);
        assert_eq!((c.removed, c.kept), (2, 1), "the stale one and the orphan go");
        assert!(new.exists());
        assert!(c.freed > 0);
        assert_eq!(std::fs::read_dir(&td).unwrap().count(), 2, "one png and its .src");
    }

    #[test]
    fn past_the_limit_the_oldest_go() {
        let d = temp("prune");
        let td = d.join(DIR);
        let mut names = vec![];
        for i in 0..4 {
            let src = d.join(format!("p{i}.png"));
            let t = SystemTime::UNIX_EPOCH + Duration::from_secs(i);
            let p = store(&td, &src, t, 400, &picture(64, 64), u64::MAX).unwrap();
            // last used one after another
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() + Duration::from_secs(i * 10)).unwrap();
            names.push(p);
        }
        let one = std::fs::metadata(&names[0]).unwrap().len();
        let total: u64 = names.iter().map(|p| std::fs::metadata(p).unwrap().len()).sum();
        let gone = prune(&td, total - one);
        assert_eq!(gone, 1);
        assert!(!names[0].exists(), "the least recently used");
        assert!(!names[0].with_extension("src").exists());
        assert!(names[1..].iter().all(|p| p.exists()));
    }
}
