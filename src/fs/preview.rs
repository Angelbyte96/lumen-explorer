//! What the preview panel shows for an entry, loaded on a background thread.
//!
//! One worker thread serves every request and always jumps to the newest one,
//! so holding an arrow key over a folder of photos never decodes them all.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::i18n::tr;

use super::entry::Entry;
use super::lister::read_entries;

/// Text files are read up to this many bytes; the rest is not shown.
pub const TEXT_LIMIT: usize = 256 * 1024;
/// Image files above this size are not decoded.
pub const IMAGE_LIMIT: u64 = 50 * 1024 * 1024;
/// RAM the decoder may use. A small file can claim a huge picture; this still
/// admits a 48-megapixel photo (8000 x 6000 RGBA is 183 MiB).
pub const IMAGE_MEMORY_LIMIT: u64 = 192 * 1024 * 1024;
/// Decoded images are scaled down so their longest side fits this.
pub const IMAGE_MAX_SIDE: u32 = 2048;
/// A PDF's first page is drawn with its longest side this long.
pub const PDF_SIDE: u32 = 1024;
/// A PDF that takes longer to draw is left without a preview.
#[cfg(not(windows))]
const PDF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Decoded pixels, ready for the UI to upload as a texture.
pub struct Picture {
    /// Width and height of `rgba`, after scaling down.
    pub size: [usize; 2],
    /// Width and height of the file itself.
    pub original: [u32; 2],
    pub rgba: Vec<u8>,
}

pub enum Content {
    Folder(Result<Vec<Entry>, String>),
    Text { text: String, truncated: bool },
    Image(Picture),
    /// Nothing to show but the entry's details; the reason says why.
    Info(String),
}

/// Reads what to show for `path`. Runs on the worker thread.
pub fn load(path: &Path) -> Content {
    // Follows links, so a link to a folder previews the folder.
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) => return Content::Info(tr!("Cannot read: {0}", err)),
    };
    if meta.is_dir() {
        return Content::Folder(read_entries(path).map_err(|e| e.to_string()));
    }
    // FIFOs and devices block or never end when read.
    if !meta.is_file() {
        return Content::Info(tr!("Special file: no preview").into());
    }
    if has_extension(path, &["pdf"]) {
        return pdf_page(path);
    }
    if super::video::is_video(path) {
        return video_content(super::video::frame(path, IMAGE_MAX_SIDE));
    }
    if super::heif::is_heif(path) {
        if meta.len() > IMAGE_LIMIT {
            return Content::Info(tr!("Image larger than 50 MB: no preview").into());
        }
        return heif_content(super::heif::picture(path, IMAGE_MAX_SIDE, false));
    }
    if super::svg::is_svg(path) {
        if meta.len() > IMAGE_LIMIT {
            return Content::Info(tr!("Image larger than 50 MB: no preview").into());
        }
        return super::svg::picture(path, IMAGE_MAX_SIDE).map_or_else(|| Content::Info(tr!("Cannot preview this image").into()), Content::Image);
    }
    if is_image(path) {
        if meta.len() > IMAGE_LIMIT {
            return Content::Info(tr!("Image larger than 50 MB: no preview").into());
        }
        return match decode_image(path) {
            Ok(picture) => Content::Image(picture),
            Err(image::ImageError::Limits(_)) => Content::Info(tr!("Image too large to preview").into()),
            Err(err) => Content::Info(tr!("Cannot read image: {0}", err)),
        };
    }
    match read_text(path) {
        Ok(Some((text, truncated))) => Content::Text { text, truncated },
        Ok(None) => Content::Info(tr!("Binary file: no preview").into()),
        Err(err) => Content::Info(tr!("Cannot read: {0}", err)),
    }
}

pub(crate) fn is_image(path: &Path) -> bool {
    has_extension(path, &["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tif", "tiff"])
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.contains(&e.to_ascii_lowercase().as_str()))
}

/// A PDF's first page, drawn by poppler's pdftoppm (the system's renderer;
/// nothing is added to Lumen).
#[cfg(not(windows))]
fn pdf_page(path: &Path) -> Content {
    pdf_page_with("pdftoppm", path)
}

#[cfg(not(windows))]
fn pdf_page_with(program: &str, path: &Path) -> Content {
    let mut command = std::process::Command::new(program);
    command
        .args(["-png", "-f", "1", "-l", "1", "-singlefile", "-scale-to"])
        .arg(PDF_SIDE.to_string())
        .arg(path);
    match run_for(command, PDF_TIMEOUT) {
        Ok(png) => match decode_reader(image::ImageReader::new(std::io::Cursor::new(png))) {
            Ok(picture) => Content::Image(picture),
            Err(_) => Content::Info(tr!("Cannot preview this PDF").into()),
        },
        Err(RunError::Missing) => Content::Info(tr!("Install poppler-utils to preview PDFs").into()),
        Err(RunError::TimedOut) => Content::Info(tr!("This PDF takes too long to preview").into()),
        Err(RunError::Failed) => Content::Info(tr!("Cannot preview this PDF").into()),
    }
}

/// A PDF's first page, drawn by Windows' own PDF renderer.
#[cfg(windows)]
fn pdf_page(path: &Path) -> Content {
    let picture = crate::fs::pdf::first_page_png(path, PDF_SIDE)
        .ok()
        .and_then(|png| decode_reader(image::ImageReader::new(std::io::Cursor::new(png))).ok());
    match picture {
        Some(picture) => Content::Image(picture),
        None => Content::Info(tr!("Cannot preview this PDF").into()),
    }
}

/// A video's frame, or why there is none.
fn video_content(frame: Result<Picture, super::video::Failure>) -> Content {
    use super::video::Failure;
    match frame {
        Ok(picture) => Content::Image(picture),
        #[cfg(not(windows))]
        Err(Failure::Missing) => Content::Info(tr!("Install ffmpeg to preview videos").into()),
        #[cfg(not(windows))]
        Err(Failure::TimedOut) => Content::Info(tr!("This video takes too long to preview").into()),
        Err(Failure::Failed) => Content::Info(tr!("Cannot preview this video").into()),
    }
}

fn heif_content(picture: Result<Picture, super::heif::Failure>) -> Content {
    use super::heif::Failure;
    match picture {
        Ok(picture) => Content::Image(picture),
        #[cfg(not(windows))]
        Err(Failure::Missing) => Content::Info(tr!("Install heif-thumbnailer to preview HEIC and AVIF images").into()),
        #[cfg(not(windows))]
        Err(Failure::TimedOut) => Content::Info(tr!("This image takes too long to preview").into()),
        Err(Failure::Failed) => Content::Info(tr!("Cannot preview this image").into()),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RunError {
    /// The program is not installed.
    Missing,
    /// It ran past the time allowed and was stopped.
    TimedOut,
    /// It failed or could not be read.
    Failed,
}

/// Runs `command` and returns what it wrote, stopping it after `timeout`.
pub(crate) fn run_for(mut command: std::process::Command, timeout: std::time::Duration) -> Result<Vec<u8>, RunError> {
    use std::process::Stdio;
    // No console window flashing up for a console program.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    let mut child = match command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(RunError::Missing),
        Err(_) => return Err(RunError::Failed),
    };
    // Read on its own thread: a full pipe would otherwise stall the child.
    let mut stdout = child.stdout.take().ok_or(RunError::Failed)?;
    let reader = thread::spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => thread::sleep(std::time::Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::TimedOut);
            }
        }
    };
    let out = reader.join().map_err(|_| RunError::Failed)?.map_err(|_| RunError::Failed)?;
    if status.success() { Ok(out) } else { Err(RunError::Failed) }
}

fn decode_image(path: &Path) -> Result<Picture, image::ImageError> {
    decode_fit(path, IMAGE_MAX_SIDE)
}

/// The image at `path`, scaled down so its longest side fits `side`.
pub(crate) fn decode_fit(path: &Path, side: u32) -> Result<Picture, image::ImageError> {
    // The format comes from the bytes, so a PNG named .jpg still works.
    decode_reader_fit(image::ImageReader::open(path)?, side)
}

pub(crate) fn decode_reader<R: std::io::BufRead + std::io::Seek>(reader: image::ImageReader<R>) -> Result<Picture, image::ImageError> {
    decode_reader_fit(reader, IMAGE_MAX_SIDE)
}

pub(crate) fn decode_reader_fit<R: std::io::BufRead + std::io::Seek>(reader: image::ImageReader<R>, side: u32) -> Result<Picture, image::ImageError> {
    // The size in the header is checked against the limit before any pixel is read.
    let mut reader = reader.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(IMAGE_MEMORY_LIMIT);
    reader.limits(limits);
    let mut image = reader.decode()?;
    let original = [image.width(), image.height()];
    if original.iter().any(|&length| length > side) {
        image = image.thumbnail(side, side);
    }
    let rgba = image.into_rgba8();
    Ok(Picture {
        size: [rgba.width() as usize, rgba.height() as usize],
        original,
        rgba: rgba.into_raw(),
    })
}

/// The first `TEXT_LIMIT` bytes as text and whether there was more, or `None`
/// for binary content (a NUL byte or invalid UTF-8).
fn read_text(path: &Path) -> std::io::Result<Option<(String, bool)>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(TEXT_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT);
    if bytes.contains(&0) {
        return Ok(None);
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some((text, truncated))),
        // The limit cut a multi-byte character: drop its first half.
        Err(err) if truncated && err.utf8_error().error_len().is_none() => {
            let valid = err.utf8_error().valid_up_to();
            let mut bytes = err.into_bytes();
            bytes.truncate(valid);
            Ok(String::from_utf8(bytes).ok().map(|text| (text, true)))
        }
        Err(_) => Ok(None),
    }
}

/// Result of one request.
pub struct Preview {
    pub id: u64,
    pub path: PathBuf,
    pub content: Content,
}

type Wake = Box<dyn FnOnce() + Send>;

pub struct Previewer {
    requests: Sender<(u64, PathBuf, Wake)>,
    results: Receiver<Preview>,
    latest_id: u64,
}

impl Previewer {
    /// Starts the worker; it stops when the previewer is dropped.
    pub fn new() -> Self {
        let (requests, inbox) = mpsc::channel::<(u64, PathBuf, Wake)>();
        let (outbox, results) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(mut request) = inbox.recv() {
                // Older requests are stale already: skip to the newest.
                while let Ok(newer) = inbox.try_recv() {
                    request = newer;
                }
                let (id, path, wake) = request;
                let content = load(&path);
                if outbox.send(Preview { id, path, content }).is_err() {
                    return;
                }
                wake();
            }
        });
        Self { requests, results, latest_id: 0 }
    }

    /// Asks for a preview of `path`; `on_done` runs on the worker when it is ready.
    pub fn request(&mut self, path: PathBuf, on_done: impl FnOnce() + Send + 'static) -> u64 {
        self.latest_id += 1;
        // The worker only stops when `self` is dropped, so this cannot fail.
        let _ = self.requests.send((self.latest_id, path, Box::new(on_done)));
        self.latest_id
    }

    /// The preview of the most recent request, once ready.
    pub fn poll(&self) -> Option<Preview> {
        let mut newest = None;
        while let Ok(preview) = self.results.try_recv() {
            if preview.id == self.latest_id {
                newest = Some(preview);
            }
        }
        newest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::ops::tests::fresh_fixture;
    use std::time::Duration;

    #[test]
    fn an_animated_gif_shows_its_first_frame() {
        use image::codecs::gif::GifEncoder;
        let dir = fresh_fixture("preview-gif-frame");
        let mut encoder = GifEncoder::new(std::fs::File::create(dir.join("anim.gif")).unwrap());
        let red = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        let blue = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 255, 255]));
        encoder.encode_frames(vec![image::Frame::new(red), image::Frame::new(blue)]).unwrap();
        drop(encoder);
        let Content::Image(picture) = load(&dir.join("anim.gif")) else { panic!("not an image") };
        assert_eq!(&picture.rgba[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn new_formats_obey_the_size_and_memory_limits() {
        let dir = fresh_fixture("preview-new-limits");
        for name in ["big.webp", "big.gif", "big.bmp", "big.ico", "big.tiff"] {
            std::fs::File::create(dir.join(name)).unwrap().set_len(IMAGE_LIMIT + 1).unwrap();
            assert!(matches!(load(&dir.join(name)), Content::Info(s) if s == "Image larger than 50 MB: no preview"), "{name}");
            assert!(crate::fs::thumbs::thumbnail(&dir.join(name)).is_none(), "{name}");
        }
        // A WebP header claiming 16384 x 16384 pixels (1 GiB of RGBA).
        let bits: u32 = 16383 | (16383 << 14);
        let mut vp8l = vec![0x2f];
        vp8l.extend(bits.to_le_bytes());
        vp8l.extend([0u8; 11]);
        let mut webp = b"RIFF".to_vec();
        webp.extend(((12 + vp8l.len()) as u32).to_le_bytes());
        webp.extend(b"WEBPVP8L");
        webp.extend((vp8l.len() as u32).to_le_bytes());
        webp.extend(&vp8l);
        std::fs::write(dir.join("huge.webp"), &webp).unwrap();
        assert!(matches!(load(&dir.join("huge.webp")), Content::Info(s) if s == "Image too large to preview"));
        assert!(crate::fs::thumbs::thumbnail(&dir.join("huge.webp")).is_none());
    }

    fn text_of(content: Content) -> (String, bool) {
        match content {
            Content::Text { text, truncated } => (text, truncated),
            _ => panic!("expected text"),
        }
    }

    fn info_of(content: Content) -> String {
        match content {
            Content::Info(reason) => reason,
            _ => panic!("expected info"),
        }
    }

    fn picture_of(content: Content) -> Picture {
        match content {
            Content::Image(picture) => picture,
            Content::Info(reason) => panic!("expected an image, got info: {reason}"),
            _ => panic!("expected an image"),
        }
    }

    /// A one-page PDF, 200 x 100 points, its left half red, with a correct xref.
    fn write_pdf(path: &Path) {
        let content = "1 0 0 rg 0 0 100 100 re f\n";
        let objects = [
            "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R>>".to_owned(),
            format!("<</Length {}>>stream\n{content}endstream", content.len()),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        let xref = pdf.len();
        pdf += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for offset in offsets {
            pdf += &format!("{offset:010} 00000 n \n");
        }
        pdf += &format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
        std::fs::write(path, pdf).unwrap();
    }

    #[test]
    fn a_pdf_shows_its_first_page() {
        let dir = fresh_fixture("preview-pdf");
        write_pdf(&dir.join("page.PDF"));
        let picture = picture_of(load(&dir.join("page.PDF")));
        let [w, h] = picture.size;
        assert_eq!((w, h), (PDF_SIDE as usize, PDF_SIDE as usize / 2), "the page's shape, longest side {PDF_SIDE}");
        let pixel = |x: usize, y: usize| &picture.rgba[(y * w + x) * 4..][..4];
        assert_eq!(pixel(w / 4, h / 2), [255, 0, 0, 255], "the red half");
        assert_eq!(pixel(3 * w / 4, h / 2), [255, 255, 255, 255], "the blank half");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_broken_pdf_or_no_poppler_says_why() {
        let dir = fresh_fixture("preview-pdf-broken");
        std::fs::write(dir.join("bad.pdf"), "not a pdf").unwrap();
        assert_eq!(info_of(load(&dir.join("bad.pdf"))), "Cannot preview this PDF");
        write_pdf(&dir.join("good.pdf"));
        assert_eq!(info_of(pdf_page_with("lumen-no-such-pdftoppm", &dir.join("good.pdf"))), "Install poppler-utils to preview PDFs");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_video_shows_a_frame_with_its_own_size() {
        let dir = fresh_fixture("preview-video");
        crate::fs::video::tests::write_video(&dir.join("clip.MP4"), 320, 160, 2.0);
        let picture = picture_of(load(&dir.join("clip.MP4")));
        assert_eq!((picture.size, picture.original), ([320, 160], [320, 160]));
    }

    #[test]
    fn a_video_without_a_frame_says_why() {
        let dir = fresh_fixture("preview-video-broken");
        std::fs::write(dir.join("bad.mkv"), "not a video").unwrap();
        assert_eq!(info_of(load(&dir.join("bad.mkv"))), "Cannot preview this video");
        #[cfg(not(windows))]
        {
            use crate::fs::video::Failure;
            assert_eq!(info_of(video_content(Err(Failure::Missing))), "Install ffmpeg to preview videos");
            assert_eq!(info_of(video_content(Err(Failure::TimedOut))), "This video takes too long to preview");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_broken_pdf_says_why() {
        let dir = fresh_fixture("preview-pdf-broken-windows");
        std::fs::write(dir.join("bad.pdf"), "not a pdf").unwrap();
        assert_eq!(info_of(load(&dir.join("bad.pdf"))), "Cannot preview this PDF");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_renderer_that_hangs_is_stopped() {
        let started = std::time::Instant::now();
        let mut sleeper = std::process::Command::new("sleep");
        sleeper.arg("10");
        assert_eq!(run_for(sleeper, Duration::from_millis(200)), Err(RunError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(3), "killed, not waited for");
        let mut echo = std::process::Command::new("printf");
        echo.arg("hi");
        assert_eq!(run_for(echo, Duration::from_secs(5)), Ok(b"hi".to_vec()));
        let mut fails = std::process::Command::new("false");
        fails.arg("x");
        assert_eq!(run_for(fails, Duration::from_secs(5)), Err(RunError::Failed));
    }

    #[test]
    fn a_folder_shows_its_entries_in_list_order() {
        let dir = fresh_fixture("preview-folder");
        std::fs::create_dir_all(dir.join("inner/zdir")).unwrap();
        std::fs::write(dir.join("inner/b.txt"), "").unwrap();
        std::fs::write(dir.join("inner/A.txt"), "").unwrap();
        let Content::Folder(Ok(entries)) = load(&dir.join("inner")) else { panic!("folder") };
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["zdir", "A.txt", "b.txt"]);
    }

    #[test]
    fn a_small_text_file_is_shown_whole() {
        let dir = fresh_fixture("preview-text");
        std::fs::write(dir.join("main.ts"), "const a = 1;\nexport {};\n").unwrap();
        assert_eq!(text_of(load(&dir.join("main.ts"))), ("const a = 1;\nexport {};\n".into(), false));
        std::fs::write(dir.join("empty.sql"), "").unwrap();
        assert_eq!(text_of(load(&dir.join("empty.sql"))), (String::new(), false));
    }

    #[test]
    fn a_big_text_file_stops_at_the_limit_on_a_character_boundary() {
        let dir = fresh_fixture("preview-big-text");
        // "ñ" is two bytes; with one leading byte the limit falls inside one.
        let body = format!("x{}", "ñ".repeat(TEXT_LIMIT));
        std::fs::write(dir.join("big.txt"), &body).unwrap();
        let (text, truncated) = text_of(load(&dir.join("big.txt")));
        assert!(truncated);
        assert_eq!(text.len(), TEXT_LIMIT - 1, "the half character is dropped");
        assert!(body.starts_with(&text));
    }

    #[test]
    fn binary_files_are_not_shown_as_text() {
        let dir = fresh_fixture("preview-binary");
        std::fs::write(dir.join("app.bin"), b"ELF\x00\x01\x02").unwrap();
        assert_eq!(info_of(load(&dir.join("app.bin"))), "Binary file: no preview");
        std::fs::write(dir.join("latin1.txt"), b"caf\xE9 au lait").unwrap();
        assert_eq!(info_of(load(&dir.join("latin1.txt"))), "Binary file: no preview");
    }

    #[test]
    fn png_and_jpeg_images_are_decoded() {
        let dir = fresh_fixture("preview-images");
        image::RgbImage::from_pixel(30, 20, image::Rgb([200, 10, 10]))
            .save(dir.join("red.png"))
            .unwrap();
        image::RgbImage::from_pixel(16, 8, image::Rgb([10, 200, 10]))
            .save(dir.join("green.JPG"))
            .unwrap();
        let png = picture_of(load(&dir.join("red.png")));
        assert_eq!((png.size, png.original), ([30, 20], [30, 20]));
        assert_eq!(png.rgba.len(), 30 * 20 * 4);
        assert_eq!(&png.rgba[..4], [200, 10, 10, 255]);
        let jpeg = picture_of(load(&dir.join("green.JPG")));
        assert_eq!((jpeg.size, jpeg.original), ([16, 8], [16, 8]));
    }

    #[test]
    fn large_images_are_scaled_down_keeping_their_shape() {
        let dir = fresh_fixture("preview-wide");
        image::GrayImage::new(IMAGE_MAX_SIDE * 2, 512).save(dir.join("wide.png")).unwrap();
        let picture = picture_of(load(&dir.join("wide.png")));
        assert_eq!(picture.original, [IMAGE_MAX_SIDE * 2, 512]);
        assert_eq!(picture.size, [IMAGE_MAX_SIDE as usize, 256]);
        assert_eq!(picture.rgba.len(), IMAGE_MAX_SIDE as usize * 256 * 4);
    }

    #[test]
    fn huge_or_broken_images_are_not_decoded() {
        let dir = fresh_fixture("preview-bad-images");
        // Sparse: takes no disk space, but reports more than the limit.
        let huge = File::create(dir.join("huge.png")).unwrap();
        huge.set_len(IMAGE_LIMIT + 1).unwrap();
        assert_eq!(info_of(load(&dir.join("huge.png"))), "Image larger than 50 MB: no preview");
        std::fs::write(dir.join("broken.jpeg"), b"not really a jpeg").unwrap();
        assert!(info_of(load(&dir.join("broken.jpeg"))).starts_with("Cannot read image: "));
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    /// A PNG whose header claims `width` x `height` (8-bit, `color` type), with
    /// no real pixel data: enough to test the size check without the memory.
    fn png_header_only(path: &Path, width: u32, height: u32, color: u8) {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend(width.to_be_bytes());
        ihdr.extend(height.to_be_bytes());
        ihdr.extend([8, color, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        // The decoder reads up to the first data chunk before it knows the size.
        for chunk in [ihdr, b"IDAT".to_vec(), b"IEND".to_vec()] {
            png.extend((chunk.len() as u32 - 4).to_be_bytes());
            png.extend(&chunk);
            png.extend(crc32(&chunk).to_be_bytes());
        }
        std::fs::write(path, png).unwrap();
    }

    #[test]
    fn images_that_would_take_too_much_memory_are_refused_before_decoding() {
        let dir = fresh_fixture("preview-bomb");
        // 7200 x 7200 RGBA needs 207 MB of RAM, over the limit.
        png_header_only(&dir.join("bomb.png"), 7200, 7200, 6);
        assert_eq!(info_of(load(&dir.join("bomb.png"))), "Image too large to preview");
        // A 48-megapixel photo (8000 x 6000 RGB, 144 MB) is still accepted:
        // here it fails later, only because the pixel data is missing.
        png_header_only(&dir.join("photo.png"), 8000, 6000, 2);
        let reason = info_of(load(&dir.join("photo.png")));
        assert!(reason.starts_with("Cannot read image: "), "{reason}");
    }

    #[test]
    #[cfg(unix)] // FIFOs
    fn special_files_are_never_opened() {
        let dir = fresh_fixture("preview-fifo");
        let made = std::process::Command::new("mkfifo").arg(dir.join("pipe")).status();
        assert!(made.unwrap().success());
        // Opening a FIFO with no writer would block this test forever.
        assert_eq!(info_of(load(&dir.join("pipe"))), "Special file: no preview");
    }

    #[test]
    fn a_missing_entry_says_so() {
        let dir = fresh_fixture("preview-missing");
        assert!(info_of(load(&dir.join("gone.txt"))).starts_with("Cannot read: "));
    }

    #[test]
    fn the_previewer_delivers_only_the_latest_request() {
        let dir = fresh_fixture("preview-latest");
        std::fs::write(dir.join("a.txt"), "A").unwrap();
        std::fs::write(dir.join("b.txt"), "B").unwrap();
        let mut previewer = Previewer::new();
        let (tx, done) = mpsc::channel();
        let tx2 = tx.clone();
        let first = previewer.request(dir.join("a.txt"), move || { let _ = tx2.send(()); });
        let second = previewer.request(dir.join("b.txt"), move || { let _ = tx.send(()); });
        assert!(second > first);
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        // The first request may or may not have run; only the second is reported.
        let mut got = None;
        for _ in 0..50 {
            if let Some(preview) = previewer.poll() {
                got = Some(preview);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let preview = got.expect("latest preview");
        assert_eq!((preview.id, preview.path.clone()), (second, dir.join("b.txt")));
        assert_eq!(text_of(preview.content).0, "B");
        assert!(previewer.poll().is_none());
    }
}
