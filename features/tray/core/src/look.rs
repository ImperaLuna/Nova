use crate::property::Property;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const PASSIVE: &str = "Passive";
const NEEDS_ATTENTION: &str = "NeedsAttention";
const NO_MENU: [&str; 3] = ["", "/", "/NO_DBUSMENU"];
const MAX_SIDE: i32 = 256;
pub const MAX_PIXMAPS: usize = 16;
const DRAWN_EXTENSIONS: [&str; 2] = ["png", "svg"];
// nova-ui's decoder reads no XPM: https://docs.rs/image/0.25.10/image/enum.ImageFormat.html
const LAST_RESORT_EXTENSIONS: [&str; 1] = ["xpm"];
const MAX_FOLDER_DEPTH: usize = 3;

pub type Pixmap = (i32, i32, Vec<u8>);

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Props {
    pub status: String,
    pub icon_name: String,
    pub icon_pixmap: Vec<Pixmap>,
    pub attention_icon_name: String,
    pub attention_icon_pixmap: Vec<Pixmap>,
    pub icon_theme_path: String,
    pub item_is_menu: bool,
    pub menu: String,
}

impl Props {
    pub fn from_all(all: HashMap<&str, Property>) -> Self {
        let mut props = Self::default();
        for (name, value) in all {
            match (name, value) {
                ("Status", Property::Text(status)) => props.status = status,
                ("IconName", Property::Text(name)) => props.icon_name = name,
                ("IconPixmap", Property::Pixmaps(pixmaps)) => props.icon_pixmap = pixmaps,
                ("AttentionIconName", Property::Text(name)) => props.attention_icon_name = name,
                ("AttentionIconPixmap", Property::Pixmaps(pixmaps)) => props.attention_icon_pixmap = pixmaps,
                ("IconThemePath", Property::Text(folder)) => props.icon_theme_path = folder,
                ("ItemIsMenu", Property::Flag(is_menu)) => props.item_is_menu = is_menu,
                ("Menu", Property::Path(menu)) => props.menu = menu,
                _ => {}
            }
        }
        props
    }

    pub fn passive(&self) -> bool {
        self.status == PASSIVE
    }

    pub fn attention(&self) -> bool {
        self.status == NEEDS_ATTENTION
    }

    pub fn menu_path(&self) -> Option<String> {
        (!NO_MENU.contains(&self.menu.as_str())).then(|| self.menu.clone())
    }

    fn picture(&self) -> (&str, &[Pixmap]) {
        let has_attention_picture = !self.attention_icon_name.is_empty() || !self.attention_icon_pixmap.is_empty();
        if self.attention() && has_attention_picture {
            (&self.attention_icon_name, &self.attention_icon_pixmap)
        } else {
            (&self.icon_name, &self.icon_pixmap)
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Look {
    pub icon: Option<String>,
    pub passive: bool,
    pub attention: bool,
    pub menu_path: Option<String>,
    pub is_menu: bool,
    pub written: Option<PathBuf>,
}

pub struct Pictures<'a> {
    pub icons: &'a nova_icons::Icons,
    pub folder: &'a Path,
}

impl Pictures<'_> {
    pub fn look(&self, props: &Props, serial: u64, old: Option<&Path>) -> Look {
        let (name, pixmaps) = props.picture();
        let named = self.named(name, &props.icon_theme_path);
        let written = if named.is_some() { None } else { self.write(pixmaps, serial) };
        if let Some(old) = old
            && written.as_deref() != Some(old)
        {
            remove(old);
        }
        let icon = named
            .or_else(|| written.as_ref().map(|path| path.to_string_lossy().into_owned()))
            .or_else(|| in_own_folder(&props.icon_theme_path, name, &LAST_RESORT_EXTENSIONS));
        Look {
            icon,
            passive: props.passive(),
            attention: props.attention(),
            menu_path: props.menu_path(),
            is_menu: props.item_is_menu,
            written,
        }
    }

    fn named(&self, name: &str, folder: &str) -> Option<String> {
        if name.is_empty() {
            return None;
        }
        let path = Path::new(name);
        if path.is_absolute() {
            return path.is_file().then(|| name.to_string());
        }
        in_own_folder(folder, name, &DRAWN_EXTENSIONS).or_else(|| self.icons.find(name))
    }

    fn write(&self, pixmaps: &[Pixmap], serial: u64) -> Option<PathBuf> {
        let (width, height, rgba) = largest(pixmaps)?;
        let png = encode(width, height, &rgba)?;
        let path = self.folder.join(format!("{serial}-{:016x}.png", content_hash(&png)));
        if path.is_file() {
            return Some(path);
        }
        std::fs::create_dir_all(self.folder).ok()?;
        nova_base::state_file::write(&path, &png).ok()?;
        Some(path)
    }
}

pub fn fits(width: i32, height: i32, pixels: &[u8]) -> bool {
    (1..=MAX_SIDE).contains(&width)
        && (1..=MAX_SIDE).contains(&height)
        && i64::try_from(pixels.len()).is_ok_and(|len| len == i64::from(width) * i64::from(height) * 4)
}

fn largest(pixmaps: &[Pixmap]) -> Option<(u32, u32, Vec<u8>)> {
    let (width, height, argb) = pixmaps.iter().max_by_key(|(width, height, _)| width * height)?;
    let rgba = argb.as_chunks::<4>().0.iter().flat_map(|&[a, r, g, b]| [r, g, b, a]).collect();
    Some((u32::try_from(*width).ok()?, u32::try_from(*height).ok()?, rgba))
}

fn encode(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(png)
}

fn content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn in_own_folder(folder: &str, name: &str, extensions: &[&str]) -> Option<String> {
    if folder.is_empty() || !is_plain_name(name) {
        return None;
    }
    let found = in_folder(Path::new(folder), name, extensions, MAX_FOLDER_DEPTH)?;
    Some(found.to_string_lossy().into_owned())
}

fn in_folder(folder: &Path, name: &str, extensions: &[&str], depth: usize) -> Option<PathBuf> {
    let here =
        extensions.iter().map(|extension| folder.join(format!("{name}.{extension}"))).find(|path| path.is_file());
    if here.is_some() || depth == 0 {
        return here;
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    folders.sort_by_key(|path| std::cmp::Reverse(leading_number(path)));
    folders.into_iter().find_map(|inner| in_folder(&inner, name, extensions, depth - 1))
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.starts_with('.') && !name.contains(['/', '\\', '\0'])
}

fn leading_number(path: &Path) -> u32 {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    name.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
}

pub fn remove(path: &Path) {
    let _ = std::fs::remove_file(path);
}

pub fn clear(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|extension| extension == "png") {
            remove(&entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_test_support::TempDir;

    fn icons(dir: &Path) -> nova_icons::Icons {
        let hicolor = dir.join("share/icons/hicolor");
        std::fs::create_dir_all(&hicolor).unwrap();
        std::fs::write(
            hicolor.join("index.theme"),
            "[Icon Theme]\nDirectories=48x48/apps\n[48x48/apps]\nSize=48\nType=Fixed\n",
        )
        .unwrap();
        nova_icons::Icons::new(nova_icons::HICOLOR.into(), &[dir.join("share")], None)
    }

    #[test]
    fn pixels_become_a_png_named_by_their_content() {
        let dir = TempDir::new("tray-look-pixels");
        let icons = icons(&dir);
        let pictures = Pictures { icons: &icons, folder: &dir.join("tray") };
        let props = Props {
            icon_pixmap: vec![(1, 1, vec![255, 255, 0, 0]), (2, 1, vec![255, 0, 255, 0, 128, 0, 0, 255])],
            ..Props::default()
        };
        let look = pictures.look(&props, 7, None);
        let written = look.written.clone().unwrap();
        assert_eq!(look.icon.as_deref(), written.to_str());
        assert!(written.file_name().unwrap().to_str().unwrap().starts_with("7-"));
        let mut reader = png::Decoder::new(std::io::Cursor::new(std::fs::read(&written).unwrap())).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(&pixels[..8], &[0, 255, 0, 255, 0, 0, 255, 128], "ARGB became RGBA");

        let again = Props { icon_pixmap: vec![(1, 1, vec![255, 0, 0, 255])], ..Props::default() };
        let newer = pictures.look(&again, 7, Some(&written));
        assert_ne!(newer.written, Some(written.clone()));
        assert!(!written.exists(), "the old picture is removed");
        clear(&dir.join("tray"));
        assert!(!newer.written.unwrap().exists());
    }

    #[test]
    fn a_name_is_found_in_the_item_s_own_folder_before_the_theme() {
        let dir = TempDir::new("tray-look-named");
        let own = dir.join("own/hicolor/22x22/apps");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("spotify-linux-32.png"), b"png").unwrap();
        let themed = dir.join("share/icons/hicolor/48x48/apps");
        std::fs::create_dir_all(&themed).unwrap();
        std::fs::write(themed.join("steam.png"), b"png").unwrap();
        let icons = icons(&dir);
        let pictures = Pictures { icons: &icons, folder: &dir.join("tray") };
        let spotify = Props {
            icon_name: "spotify-linux-32".into(),
            icon_theme_path: dir.join("own").to_string_lossy().into_owned(),
            ..Props::default()
        };
        assert_eq!(
            pictures.look(&spotify, 1, None).icon,
            Some(own.join("spotify-linux-32.png").to_string_lossy().into())
        );
        let steam = Props { icon_name: "steam".into(), ..Props::default() };
        assert_eq!(pictures.look(&steam, 2, None).icon, Some(themed.join("steam.png").to_string_lossy().into()));
        let missing = Props { icon_name: "nothing-like-it".into(), ..Props::default() };
        assert_eq!(pictures.look(&missing, 3, None).icon, None);
    }

    #[test]
    fn asking_for_attention_shows_the_attention_picture() {
        let dir = TempDir::new("tray-look-attention");
        let folder = dir.join("share/icons/hicolor/48x48/apps");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["chat", "chat-unread"] {
            std::fs::write(folder.join(format!("{name}.png")), b"png").unwrap();
        }
        let icons = icons(&dir);
        let pictures = Pictures { icons: &icons, folder: &dir.join("tray") };
        let mut props = Props {
            status: "Active".into(),
            icon_name: "chat".into(),
            attention_icon_name: "chat-unread".into(),
            menu: "/MenuBar".into(),
            ..Props::default()
        };
        let calm = pictures.look(&props, 1, None);
        assert!(!calm.attention);
        assert!(calm.icon.unwrap().ends_with("chat.png"));
        assert_eq!(calm.menu_path.as_deref(), Some("/MenuBar"));
        props.status = NEEDS_ATTENTION.into();
        let asking = pictures.look(&props, 1, None);
        assert!(asking.attention);
        assert!(asking.icon.unwrap().ends_with("chat-unread.png"));
    }

    #[test]
    fn odd_pictures_and_menus_are_left_out() {
        assert!(fits(MAX_SIDE, 1, &[0; 4 * MAX_SIDE as usize]));
        for (width, height, len) in [(2, 2, 4), (0, 0, 0), (-1, -1, 4), (MAX_SIDE + 1, 1, 4 * (MAX_SIDE as usize + 1))]
        {
            assert!(!fits(width, height, &vec![0; len]), "{width}x{height} with {len} bytes");
        }
        for menu in NO_MENU {
            assert_eq!(Props { menu: menu.into(), ..Props::default() }.menu_path(), None);
        }
    }
}
