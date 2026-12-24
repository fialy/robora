//! WebKit printing, on the main thread (this file is its own `main`):
//! the page reaches nothing, scripts don't run, and a long note becomes
//! several pages with its links. Made-up pages only.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::main()
}

#[cfg(target_os = "macos")]
mod mac {
    use learning_skills_pdf::{Job, Paper, Step};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use objc2_foundation::{NSDate, NSRunLoop};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in for the network: every request to it is counted.
    struct Listener {
        port: u16,
        hits: Arc<AtomicUsize>,
    }

    fn listener() -> Listener {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                h.fetch_add(1, Ordering::SeqCst);
                let mut s = s;
                let mut b = [0u8; 1024];
                let _ = s.read(&mut b);
                let _ = s.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/css\r\nContent-Length: 0\r\n\r\n");
            }
        });
        Listener { port, hits }
    }

    /// A page that tries every way out, with no policy of its own: only
    /// this crate's layers stand between it and the listener.
    fn hostile(port: u16) -> String {
        let u = format!("http://127.0.0.1:{port}");
        format!(
            "<!DOCTYPE html><html><head><title>start</title>\
             <link rel=stylesheet href=\"{u}/style.css\">\
             <style>@import url(\"{u}/import.css\"); body {{ background: url(\"{u}/bg.png\") }}</style></head><body>\
             <p>Words</p><img src=\"{u}/img.png\"><img src=\"file:///etc/hosts\">\
             <iframe src=\"{u}/frame\"></iframe><object data=\"{u}/obj\"></object>\
             <video src=\"{u}/v.mp4\"></video><audio src=\"{u}/a.mp3\"></audio>\
             <script>document.title = 'ran'; fetch('{u}/fetch'); new Image().src = '{u}/js.png';</script>\
             <script src=\"{u}/s.js\"></script>\
             <meta http-equiv=\"refresh\" content=\"0; url={u}/refresh\">\
             <form action=\"{u}/form\"><input type=image src=\"{u}/input.png\"></form>\
             </body></html>"
        )
    }

    fn run(mtm: MainThreadMarker, html: &str, out: &Path, without_rules: bool) -> (Step, Job) {
        let mut job = Job::start_with(mtm, html, out, Paper::A4, without_rules);
        loop {
            match job.poll() {
                Step::Working => NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02)),
                s => {
                    // A moment more, for anything still on its way out.
                    for _ in 0..25 {
                        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
                    }
                    return (s, job);
                }
            }
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lsx-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    /// Step 5's note: more than 40 blocks of every kind, with a tall photo
    /// (taller than a page) and a drawing, as the export gives them (data
    /// URIs; the drawing drawn as PNG). Returns the Markdown and the two.
    fn every_kind() -> (String, String, String) {
        use base64::Engine as _;
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let img = image::RgbImage::from_fn(1500, 2600, |x, y| image::Rgb([(x * 255 / 1499) as u8, (y * 255 / 2599) as u8, 140]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="120"><rect x="4" y="4" width="292" height="112" rx="12" fill="#e9e1d5" stroke="#7a5"/><text x="150" y="70" font-size="28" text-anchor="middle" font-family="Helvetica">A drawing</text></svg>"##;
        use learning_skills_pictures::helper::SvgPictures as _;
        let rgba = learning_skills_pictures::svg::in_process::InProcess.render(svg, 600).unwrap();
        let mut drawn = Vec::new();
        image::DynamicImage::ImageRgb8(learning_skills_pictures::svg::on_white(&rgba)).write_to(&mut std::io::Cursor::new(&mut drawn), image::ImageFormat::Png).unwrap();
        let mut md = String::new();
        md.push_str("Words **bold**, *italic*, `code`, ~~struck~~ and [a link](https://example.com/).\n\n");
        for i in 1..=3 {
            md.push_str(&format!("{} Heading {i}\n\nA paragraph under heading {i}, long enough to wrap across the page more than once so the line height shows; it goes on a little further than that.\n\n", "#".repeat(i)));
        }
        md.push_str("- a bullet\n- another\n  - nested\n\n1. first\n2. second\n\n- [ ] to do\n- [x] done\n\n");
        md.push_str("> A quote that runs over more than one line of the page, to show its rule beside every line of it.\n\n");
        md.push_str("CALLOUT\n\n---\n\n");
        md.push_str("![a tall photo](photo.png)\n\n![a drawing](fig.svg)\n\n");
        md.push_str("| # | Name | A long column of words | Last |\n|---:|---|---|:---:|\n");
        for i in 0..70 {
            md.push_str(&format!("| {i} | row {i} | words that are long enough to wrap inside their cell, row {i} | end |\n"));
        }
        md.push_str("\n```rust\n");
        for i in 0..90 {
            md.push_str(&format!("let line_{i} = \"a long code line that must wrap rather than be cut off at the page edge, number {i}\";\n"));
        }
        md.push_str("```\n\n");
        for i in 0..20 {
            md.push_str(&format!("Paragraph {i} near the end.\n\n"));
        }
        md.push_str("The last line.\n");
        (md, format!("data:image/png;base64,{}", b64(&png)), format!("data:image/png;base64,{}", b64(&drawn)))
    }

    fn pages(pdf: &[u8]) -> usize {
        let s = String::from_utf8_lossy(pdf);
        s.matches("/Type /Page").count() - s.matches("/Type /Pages").count()
    }

    /// How many pages draw the picture of this size: the pages whose
    /// resources name its image object (Quartz writes them uncompressed,
    /// wrapping long lines, so line breaks count as spaces here).
    fn pages_drawing(pdf: &[u8], w: u32, h: u32) -> usize {
        let s: String = String::from_utf8_lossy(pdf).chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
        let Some(at) = s.find(&format!("/Subtype /Image /Width {w} /Height {h} ")) else {
            return 0;
        };
        let Some(obj) = s[..at].rfind(" 0 obj") else {
            return 0;
        };
        let n = s[..obj].rsplit(|c: char| !c.is_ascii_digit()).next().unwrap_or("");
        s.matches(&format!(" {n} 0 R")).count()
    }

    pub fn main() {
        let mtm = MainThreadMarker::new().expect("the main thread");
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        let mut failed = 0;
        let mut check = |name: &str, f: &dyn Fn() -> Result<(), String>| match f() {
            Ok(()) => println!("test {name} ... ok"),
            Err(e) => {
                println!("test {name} ... FAILED: {e}");
                failed += 1;
            }
        };

        check("a_hostile_page_without_the_rules_does_reach_out (the probe works)", &|| {
            let l = listener();
            let (s, _job) = run(mtm, &hostile(l.port), &scratch("probe.pdf"), true);
            let hits = l.hits.load(Ordering::SeqCst);
            if s != Step::Done {
                return Err(format!("{s:?}"));
            }
            if hits == 0 {
                return Err("no hits: the probe can't tell a leak".into());
            }
            Ok(())
        });

        check("a_hostile_page_reaches_nothing_and_runs_no_script", &|| {
            let l = listener();
            let out = scratch("hostile.pdf");
            let (s, job) = run(mtm, &hostile(l.port), &out, false);
            let hits = l.hits.load(Ordering::SeqCst);
            if s != Step::Done {
                return Err(format!("{s:?}"));
            }
            if hits != 0 {
                return Err(format!("{hits} requests reached the listener"));
            }
            if job.page_title().as_deref() != Some("start") {
                return Err(format!("a script ran: title {:?}", job.page_title()));
            }
            if !std::fs::read(&out).map_err(|e| e.to_string())?.starts_with(b"%PDF") {
                return Err("no PDF".into());
            }
            Ok(())
        });

        check("a_long_note_becomes_several_pages_with_its_links", &|| {
            use learning_skills_core::format::html::{HtmlOptions, to_html};
            use learning_skills_core::format::markdown::from_markdown;
            let mut md = String::from("[Example](https://example.com/) and [the end](#^end00).\n\n");
            md.push_str("| Row | Text |\n|---|---|\n");
            for i in 0..120 {
                md.push_str(&format!("| {i} | Some table text in row {i} |\n"));
            }
            md.push_str("\n```rust\n");
            for i in 0..60 {
                md.push_str(&format!("fn line_{i}() {{ \"a long code line that wraps rather than running off the page, {i}\" }}\n"));
            }
            md.push_str("```\n\nThe end ^end00\n");
            let doc = learning_skills_core::Document {
                title: learning_skills_core::RichText::plain("A long note"),
                blocks: from_markdown(&md),
                ..Default::default()
            };
            let html = to_html(&doc, &HtmlOptions { here: "A long note.pdf", note_href: &|_| None, picture: &|_| None });
            let out = scratch("long.pdf");
            let (s, _job) = run(mtm, &html, &out, false);
            if s != Step::Done {
                return Err(format!("{s:?}"));
            }
            let pdf = std::fs::read(&out).map_err(|e| e.to_string())?;
            let n = pages(&pdf);
            let text = String::from_utf8_lossy(&pdf);
            if n < 3 {
                return Err(format!("{n} pages"));
            }
            if !text.contains("https://example.com/") {
                return Err("no web link".into());
            }
            println!("    ({n} pages)");
            Ok(())
        });

        check("a_note_of_every_kind_prints_whole_with_its_pictures", &|| {
            use learning_skills_core::format::html::{HtmlOptions, to_html};
            use learning_skills_core::format::markdown::from_markdown;
            let (md, photo, drawing) = every_kind();
            // A callout as the app has it (Markdown reads `[!NOTE]` as a quote).
            let blocks = from_markdown(&md)
                .into_iter()
                .map(|b| {
                    if b.text.text == "CALLOUT" {
                        let mut c = learning_skills_core::Block::new(b.id, learning_skills_core::BlockKind::Callout);
                        c.text = learning_skills_core::RichText::plain("A callout, as the app makes one.");
                        c
                    } else {
                        b
                    }
                })
                .collect();
            let doc = learning_skills_core::Document { title: learning_skills_core::RichText::plain("Every kind"), blocks, ..Default::default() };
            if doc.blocks.len() < 40 {
                return Err(format!("{} blocks", doc.blocks.len()));
            }
            let picture = |src: &str| match src {
                "photo.png" => Some(photo.clone()),
                "fig.svg" => Some(drawing.clone()),
                _ => None,
            };
            let html = to_html(&doc, &HtmlOptions { here: "Every kind.pdf", note_href: &|_| None, picture: &picture });
            if html.matches("src=\"data:image/png;base64,").count() != 2 {
                return Err("the pictures aren't on the page".into());
            }
            let out = scratch("every.pdf");
            let (s, _job) = run(mtm, &html, &out, false);
            if s != Step::Done {
                return Err(format!("{s:?}"));
            }
            let pdf = std::fs::read(&out).map_err(|e| e.to_string())?;
            let n = pages(&pdf);
            if n < 4 {
                return Err(format!("{n} pages"));
            }
            // For the eye check (export-pdf.md step 5): kept where it's asked.
            if let Ok(keep) = std::env::var("LSKILLS_PDF_KEEP") {
                std::fs::copy(&out, Path::new(&keep).join("every-kind.pdf")).map_err(|e| e.to_string())?;
            }
            // The photo is drawn on exactly one page: never left out (a
            // print before it's decoded, without `decoding="sync"`) and
            // never cut across two.
            match pages_drawing(&pdf, 1500, 2600) {
                1 => {}
                k => return Err(format!("the photo is drawn on {k} pages")),
            }
            println!("    ({n} pages)");
            Ok(())
        });

        let _ = std::fs::remove_dir_all(std::env::temp_dir().join(format!("lsx-pdf-{}", std::process::id())));
        println!("\ntest result: {}. {failed} failed", if failed == 0 { "ok" } else { "FAILED" });
        if failed > 0 {
            std::process::exit(1);
        }
    }
}
