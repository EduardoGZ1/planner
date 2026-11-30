use std::borrow::Cow;

use gpui::{AssetSource, Pixels, Result, SharedString, Styled, Svg, svg};

const ICON_FILES: [&str; 17] = [
    "logo.svg",
    "settings.svg",
    "minus.svg",
    "square.svg",
    "copy.svg",
    "x.svg",
    "calendar-days.svg",
    "chevron-left.svg",
    "chevron-right.svg",
    "sun.svg",
    "moon.svg",
    "list-filter.svg",
    "check.svg",
    "user.svg",
    "themes.svg",
    "widget.svg",
    "system.svg",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Logo,
    Settings,
    Minus,
    Square,
    Copy,
    X,
    CalendarDays,
    ChevronLeft,
    ChevronRight,
    Sun,
    Moon,
    ListFilter,
    Check,
    User,
    Themes,
    Widget,
    System,
}

impl Icon {
    const fn file(self) -> &'static str {
        match self {
            Self::Logo => "logo.svg",
            Self::Settings => "settings.svg",
            Self::Minus => "minus.svg",
            Self::Square => "square.svg",
            Self::Copy => "copy.svg",
            Self::X => "x.svg",
            Self::CalendarDays => "calendar-days.svg",
            Self::ChevronLeft => "chevron-left.svg",
            Self::ChevronRight => "chevron-right.svg",
            Self::Sun => "sun.svg",
            Self::Moon => "moon.svg",
            Self::ListFilter => "list-filter.svg",
            Self::Check => "check.svg",
            Self::User => "user.svg",
            Self::Themes => "themes.svg",
            Self::Widget => "widget.svg",
            Self::System => "system.svg",
        }
    }
}

/// Build an SVG element. Set its inherited text color at the element or parent.
pub fn icon(name: Icon, size: Pixels) -> Svg {
    svg().path(format!("icons/{}", name.file())).w(size).h(size)
}

/// Embedded Lucide SVG files, registered with `Application::with_assets`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let Some(file) = path.strip_prefix("icons/") else {
            return Ok(None);
        };
        let bytes: &'static [u8] = match file {
            "logo.svg" => include_bytes!("../assets/icons/logo.svg"),
            "settings.svg" => include_bytes!("../assets/icons/settings.svg"),
            "minus.svg" => include_bytes!("../assets/icons/minus.svg"),
            "square.svg" => include_bytes!("../assets/icons/square.svg"),
            "copy.svg" => include_bytes!("../assets/icons/copy.svg"),
            "x.svg" => include_bytes!("../assets/icons/x.svg"),
            "calendar-days.svg" => include_bytes!("../assets/icons/calendar-days.svg"),
            "chevron-left.svg" => include_bytes!("../assets/icons/chevron-left.svg"),
            "chevron-right.svg" => include_bytes!("../assets/icons/chevron-right.svg"),
            "sun.svg" => include_bytes!("../assets/icons/sun.svg"),
            "moon.svg" => include_bytes!("../assets/icons/moon.svg"),
            "list-filter.svg" => include_bytes!("../assets/icons/list-filter.svg"),
            "check.svg" => include_bytes!("../assets/icons/check.svg"),
            "user.svg" => include_bytes!("../assets/icons/user.svg"),
            "themes.svg" => include_bytes!("../assets/icons/themes.svg"),
            "widget.svg" => include_bytes!("../assets/icons/widget.svg"),
            "system.svg" => include_bytes!("../assets/icons/system.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" {
            Ok(ICON_FILES
                .iter()
                .map(|file| format!("icons/{file}").into())
                .collect())
        } else {
            Ok(Vec::new())
        }
    }
}
