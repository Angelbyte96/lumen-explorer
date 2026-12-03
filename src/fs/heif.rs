//! HEIC and AVIF images (HEIF files), for the Icons cards and the preview
//! panel, decoded by the system as videos are: libheif's `heif-thumbnailer`
//! on Linux (it puts together the tiles phones store photos in, which
//! ffmpeg does not), the shell's own thumbnail on Windows (with Windows'
//! HEIF and AV1 extensions). Nothing is added to Lumen.

use std::path::Path;

use super::preview::Picture;
pub use super::video::Failure;

const EXTENSIONS: &[&str] = &["heic", "heif", "avif"];

/// An image that takes longer to decode is left without a picture.
#[cfg(not(windows))]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

pub fn is_heif(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The image at `path`, its longest side `side` pixels at most. `stored`
/// takes the small thumbnail the file may carry (fast, for the cards)
/// instead of decoding the image itself. libheif does not tell the image's
/// own size: `original` is the picture's.
#[cfg(not(windows))]
pub fn picture(path: &Path, side: u32, stored: bool) -> Result<Picture, Failure> {
    picture_with("heif-thumbnailer", path, side, stored, TIMEOUT)
}

#[cfg(not(windows))]
fn picture_with(program: &str, path: &Path, side: u32, stored: bool, limit: std::time::Duration) -> Result<Picture, Failure> {
    use super::preview::RunError;
    let mut command = std::process::Command::new(program);
    command.args(["-s", &side.to_string()]);
    if !stored {
        command.arg("-p");
    }
    // A path starting with "-" would be read as an option; the PNG comes
    // out through the pipe run_for reads.
    command.arg(Path::new(".").join(path)).arg("/dev/stdout");
    let png = match super::preview::run_for(command, limit) {
        Ok(png) => png,
        Err(RunError::Missing) => return Err(Failure::Missing),
        Err(RunError::TimedOut) => return Err(Failure::TimedOut),
        Err(RunError::Failed) => return Err(Failure::Failed),
    };
    let mut picture = super::preview::decode_reader_fit(image::ImageReader::new(std::io::Cursor::new(png)), side).map_err(|_| Failure::Failed)?;
    picture.original = [picture.size[0] as u32, picture.size[1] as u32];
    Ok(picture)
}

/// The shell's thumbnail, as for videos; nothing when Windows cannot decode
/// the format.
#[cfg(windows)]
pub fn picture(path: &Path, side: u32, _stored: bool) -> Result<Picture, Failure> {
    super::video::frame(path, side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heif_images_are_told_by_their_extension_in_any_case() {
        for name in ["a.heic", "b.HEIF", "c.Avif"] {
            assert!(is_heif(Path::new(name)), "{name}");
        }
        for name in ["a.png", "b.heics", "avif"] {
            assert!(!is_heif(Path::new(name)), "{name}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn an_avif_gives_a_picture_scaled_to_fit_keeping_its_shape() {
        let dir = crate::fs::ops::tests::fresh_fixture("heif-avif");
        let path = dir.join("wide.avif");
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=512x256", "-frames:v", "1", "-c:v", "libaom-av1", "-still-picture", "1"])
            .arg(&path)
            .status()
            .expect("ffmpeg makes the test image");
        assert!(made.success());
        let picture = picture(&path, 128, false).expect("libheif decodes it");
        assert_eq!((picture.size, picture.original), ([128, 64], [128, 64]));
        assert_eq!(picture.rgba.len(), 128 * 64 * 4);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_broken_image_or_no_heif_thumbnailer_says_why() {
        let dir = crate::fs::ops::tests::fresh_fixture("heif-broken");
        std::fs::write(dir.join("broken.heic"), "not an image").unwrap();
        let second = std::time::Duration::from_secs(1);
        assert_eq!(picture_with("heif-thumbnailer", &dir.join("broken.heic"), 64, true, TIMEOUT).err(), Some(Failure::Failed));
        assert_eq!(picture_with("lumen-no-such-program", &dir.join("broken.heic"), 64, true, second).err(), Some(Failure::Missing));
    }
}
