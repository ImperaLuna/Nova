use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

const HEADER_BYTES: u64 = 64;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Source(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NotAnImage(String),
    Unreadable(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnImage(path) => write!(f, "{path} isn't an image, and only images can be wallpapers"),
            Self::Unreadable(why) => f.write_str(why),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Source {
    pub fn from_config(setting: &str, text: &str) -> Result<Self, String> {
        let path = nova_settings::user_path(setting, text)?;
        path.to_str().map(|path| Self(path.to_owned())).ok_or_else(|| format!("{setting} {text:?} isn't valid UTF-8"))
    }

    pub fn from_request(text: &str) -> Result<Self, String> {
        match Path::new(text).is_absolute() {
            true => Ok(Self(text.to_owned())),
            false => Err(format!("{text} isn't an absolute path")),
        }
    }

    pub fn image(&self) -> Result<PathBuf, Problem> {
        let path = PathBuf::from(&self.0);
        let unreadable = |e: std::io::Error| Problem::Unreadable(format!("can't read {self}: {e}"));
        let not_an_image = || Problem::NotAnImage(self.0.clone());
        if !path.is_absolute() || !std::fs::metadata(&path).map_err(unreadable)?.is_file() {
            return Err(not_an_image());
        }
        let mut header = Vec::new();
        std::fs::File::open(&path)
            .and_then(|file| file.take(HEADER_BYTES).read_to_end(&mut header))
            .map_err(unreadable)?;
        match imagesize::image_type(&header).is_ok() && imagesize::size(&path).is_ok() {
            true => Ok(path),
            false => Err(not_an_image()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_test_support::TempDir;

    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

    #[test]
    fn a_wallpaper_is_an_absolute_path() {
        assert!(Source::from_request("/w/dusk.jpg").is_ok());
        assert!(Source::from_request("dusk.jpg").unwrap_err().contains("isn't an absolute path"));
        assert!(Source::from_request("").is_err());
        assert!(Source::from_config("[wallpaper] path", "12a").unwrap_err().contains("absolute"));
    }

    #[test]
    fn only_images_are_wallpapers() {
        let dir = TempDir::new("wallpaper-kinds");
        let file = std::fs::File::create(dir.join("dusk.png")).unwrap();
        let mut encoder = png::Encoder::new(file, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.write_header().unwrap().write_image_data(&[0, 0, 0]).unwrap();
        std::fs::write(dir.join("logo.gif"), GIF).unwrap();
        std::fs::write(dir.join("loop.mp4"), b"\x00\x00\x00\x20ftypisom\x00\x00\x02\x00isomiso2avc1mp41").unwrap();
        std::fs::write(dir.join("cut.png"), b"\x89PNG\r\n\x1a\n\x00\x00").unwrap();
        std::fs::create_dir(dir.join("project")).unwrap();
        let image = |path: &Path| Source(path.display().to_string()).image();
        for name in ["dusk.png", "logo.gif"] {
            assert_eq!(image(&dir.join(name)), Ok(dir.join(name)));
        }
        for name in ["loop.mp4", "cut.png", "project"] {
            let problem = image(&dir.join(name)).unwrap_err();
            assert!(matches!(problem, Problem::NotAnImage(_)), "{problem:?}");
            assert!(problem.to_string().contains("only images"), "{problem}");
        }
        assert!(matches!(image(Path::new("2861349227")), Err(Problem::NotAnImage(_))));
        assert!(matches!(image(&dir.join("missing.png")), Err(Problem::Unreadable(why)) if why.contains("can't read")));
    }
}
