use std::{
    env, fs,
    fs::OpenOptions,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

const FORMAT_VERSION: u32 = 1;
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub profile_name: String,
    pub profile_email: String,
    pub profile_uid: uuid::Uuid,
    pub profile_photo: Option<String>,
    pub compact_mode: bool,
    pub purple_theme_migrated: bool,
    pub theme_mode: ThemeMode,
    /// Effective theme cache retained for older callers and preferences files.
    pub dark: bool,
    pub widget_corner: String,
    pub widget_always_on_top: bool,
    pub custom_themes: Vec<crate::themes::CustomTheme>,
    pub active_custom_theme: Option<uuid::Uuid>,
    pub active_theme_snapshot: Option<crate::themes::CustomTheme>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            profile_name: "Eduardo Gonçalves".into(),
            profile_email: String::new(),
            profile_uid: uuid::Uuid::new_v4(),
            profile_photo: None,
            compact_mode: false,
            purple_theme_migrated: false,
            theme_mode: ThemeMode::Dark,
            dark: true,
            widget_corner: "BottomRight".into(),
            widget_always_on_top: true,
            custom_themes: Vec::new(),
            active_custom_theme: None,
            active_theme_snapshot: None,
        }
    }
}

impl Preferences {
    /// Set the selected mode and refresh the legacy `dark` value.
    pub fn set_theme_mode(&mut self, mode: ThemeMode, system_dark: bool) {
        self.theme_mode = mode;
        self.dark = mode.resolve_dark(system_dark);
    }

    /// Resolve whether the UI should use dark colors for the current system theme.
    pub fn effective_dark(&self, system_dark: bool) -> bool {
        self.theme_mode.resolve_dark(system_dark)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
    MidnightPurple,
}

impl ThemeMode {
    pub const fn resolve_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark | Self::MidnightPurple => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadResult {
    Loaded(Preferences),
    Missing,
    Failed(String),
}

#[derive(Serialize, Deserialize)]
struct PreferencesFile {
    version: u32,
    profile_name: String,
    #[serde(default)]
    profile_email: String,
    #[serde(default = "uuid::Uuid::new_v4")]
    profile_uid: uuid::Uuid,
    #[serde(default)]
    profile_photo: Option<String>,
    #[serde(default)]
    compact_mode: bool,
    #[serde(default)]
    purple_theme_migrated: bool,
    dark: bool,
    #[serde(default)]
    theme_mode: Option<ThemeMode>,
    widget_corner: WidgetCorner,
    #[serde(default = "default_widget_always_on_top")]
    widget_always_on_top: bool,
    #[serde(default)]
    custom_themes: Vec<crate::themes::CustomTheme>,
    #[serde(default)]
    active_custom_theme: Option<uuid::Uuid>,
    #[serde(default)]
    active_theme_snapshot: Option<crate::themes::CustomTheme>,
}

fn default_widget_always_on_top() -> bool {
    true
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WidgetCorner {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl WidgetCorner {
    fn from_api_value(value: &str) -> io::Result<Self> {
        match value {
            "TopLeft" | "top_left" => Ok(Self::TopLeft),
            "TopCenter" | "top_center" => Ok(Self::TopCenter),
            "TopRight" | "top_right" => Ok(Self::TopRight),
            "MiddleLeft" | "middle_left" => Ok(Self::MiddleLeft),
            "MiddleRight" | "middle_right" => Ok(Self::MiddleRight),
            "BottomLeft" | "bottom_left" => Ok(Self::BottomLeft),
            "BottomCenter" | "bottom_center" => Ok(Self::BottomCenter),
            "BottomRight" | "bottom_right" => Ok(Self::BottomRight),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid widget position",
            )),
        }
    }

    fn api_value(self) -> &'static str {
        match self {
            Self::TopLeft => "TopLeft",
            Self::TopCenter => "TopCenter",
            Self::TopRight => "TopRight",
            Self::MiddleLeft => "MiddleLeft",
            Self::MiddleRight => "MiddleRight",
            Self::BottomLeft => "BottomLeft",
            Self::BottomCenter => "BottomCenter",
            Self::BottomRight => "BottomRight",
        }
    }
}

fn preferences_path() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let root = env::var_os("LOCALAPPDATA").map(PathBuf::from);

    #[cfg(not(windows))]
    let root = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));

    root.map(|root| root.join("Daymark").join("preferences.json"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "local data directory unavailable"))
}

pub fn profile_photo_path(name: &str) -> Option<PathBuf> {
    if !name.starts_with("profile-")
        || !(name.ends_with(".png") || name.ends_with(".gif"))
        || Path::new(name).file_name()?.to_str()? != name
    {
        return None;
    }
    Some(preferences_path().ok()?.parent()?.join(name))
}

pub fn store_profile_photo(source: &Path) -> io::Result<String> {
    let reader = image::ImageReader::open(source)?.with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
        )
    ) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Escolha uma imagem PNG, JPG, WebP ou GIF",
        ));
    }
    let (bytes, extension) = if reader.format() == Some(image::ImageFormat::Gif) {
        use image::AnimationDecoder;
        let bytes = fs::read(source)?;
        let decoder = image::codecs::gif::GifDecoder::new(io::Cursor::new(&bytes))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let mut count = 0;
        for frame in decoder.into_frames() {
            frame.map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            count += 1;
        }
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "O GIF não possui quadros",
            ));
        }
        (bytes, "gif")
    } else {
        let image = reader
            .decode()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
            .thumbnail(512, 512);
        let mut output = io::Cursor::new(Vec::new());
        image
            .write_to(&mut output, image::ImageFormat::Png)
            .map_err(io::Error::other)?;
        (output.into_inner(), "png")
    };
    let directory = preferences_path()?
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid preferences path"))?
        .to_path_buf();
    fs::create_dir_all(&directory)?;
    let name = format!("profile-{}.{extension}", uuid::Uuid::new_v4());
    let temporary = write_temporary_file(&directory, &bytes)?;
    if let Err(error) = atomic_replace(&temporary, &directory.join(&name)) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(name)
}

pub fn remove_profile_photo(name: &str) {
    if let Some(path) = profile_photo_path(name) {
        let _ = fs::remove_file(path);
    }
}

pub fn load() -> LoadResult {
    let path = match preferences_path() {
        Ok(path) => path,
        Err(error) => return LoadResult::Failed(error.to_string()),
    };
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return LoadResult::Missing,
        Err(error) => return LoadResult::Failed(error.to_string()),
    };
    let file: PreferencesFile = match serde_json::from_str(&contents) {
        Ok(file) => file,
        Err(error) => return LoadResult::Failed(format!("invalid preferences file: {error}")),
    };
    if file.version != FORMAT_VERSION {
        return LoadResult::Failed(format!(
            "unsupported preferences file version {}",
            file.version
        ));
    }

    let theme_mode = file.theme_mode.unwrap_or(if file.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    });

    let mut preferences = Preferences {
        profile_name: file.profile_name,
        profile_email: file.profile_email,
        profile_uid: file.profile_uid,
        profile_photo: file.profile_photo,
        compact_mode: file.compact_mode,
        purple_theme_migrated: file.purple_theme_migrated,
        theme_mode,
        dark: file.dark,
        widget_corner: file.widget_corner.api_value().into(),
        widget_always_on_top: file.widget_always_on_top,
        custom_themes: file.custom_themes,
        active_custom_theme: file.active_custom_theme,
        active_theme_snapshot: file.active_theme_snapshot,
    };
    migrate_appearance(&mut preferences);
    LoadResult::Loaded(preferences)
}

pub fn migrate_appearance(preferences: &mut Preferences) {
    let system_replacement = if preferences.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if !preferences.purple_theme_migrated {
        let id = uuid::Uuid::from_u128(0x4135a694_6178_4774_ba51_000000000001);
        if !preferences.custom_themes.iter().any(|theme| theme.id == id) {
            preferences.custom_themes.push(crate::themes::CustomTheme {
                id,
                name: "Midnight Purple".into(),
                base: ThemeMode::MidnightPurple,
                colors: Default::default(),
            });
        }
        if preferences.theme_mode == ThemeMode::MidnightPurple
            && preferences.active_custom_theme.is_none()
        {
            preferences.active_custom_theme = Some(id);
        }
        preferences.purple_theme_migrated = true;
    }
    if preferences.theme_mode == ThemeMode::System {
        preferences.theme_mode = system_replacement;
    }
    for theme in &mut preferences.custom_themes {
        if theme.base == ThemeMode::System {
            theme.base = system_replacement;
        }
    }
    if let Some(theme) = &mut preferences.active_theme_snapshot {
        if theme.base == ThemeMode::System {
            theme.base = system_replacement;
        }
    }
}

pub fn save(preferences: &Preferences) -> io::Result<()> {
    let path = preferences_path()?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid preferences path"))?;
    fs::create_dir_all(parent)?;

    let file = PreferencesFile {
        version: FORMAT_VERSION,
        profile_name: preferences.profile_name.clone(),
        profile_email: preferences.profile_email.clone(),
        profile_uid: preferences.profile_uid,
        profile_photo: preferences.profile_photo.clone(),
        compact_mode: preferences.compact_mode,
        purple_theme_migrated: preferences.purple_theme_migrated,
        dark: match preferences.theme_mode {
            ThemeMode::System => preferences.dark,
            ThemeMode::Light => false,
            ThemeMode::Dark | ThemeMode::MidnightPurple => true,
        },
        theme_mode: Some(preferences.theme_mode),
        widget_corner: WidgetCorner::from_api_value(&preferences.widget_corner)?,
        widget_always_on_top: preferences.widget_always_on_top,
        custom_themes: preferences.custom_themes.clone(),
        active_custom_theme: preferences.active_custom_theme,
        active_theme_snapshot: preferences.active_theme_snapshot.clone(),
    };
    let contents = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    let temporary = write_temporary_file(parent, &contents)?;
    if let Err(error) = atomic_replace(&temporary, &path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

fn write_temporary_file(parent: &Path, contents: &[u8]) -> io::Result<PathBuf> {
    loop {
        let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!("preferences.json.{}.{}.tmp", std::process::id(), sequence);
        let path = parent.join(name);
        let result = OpenOptions::new().create_new(true).write(true).open(&path);
        match result {
            Ok(mut file) => {
                if let Err(error) = file.write_all(contents).and_then(|_| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                drop(file);
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(not(windows))]
fn atomic_replace(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(temporary, destination)
}

#[cfg(windows)]
fn atomic_replace(temporary: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing_name: *const u16, new_name: *const u16, flags: u32) -> i32;
    }

    let temporary: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let replaced = unsafe {
        MoveFileExW(
            temporary.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if replaced == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
