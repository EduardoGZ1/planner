//! User-defined replacements for the application's original colors.
use std::{cell::RefCell, collections::BTreeMap};

use gpui::Rgba;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTheme {
    pub id: Uuid,
    pub name: String,
    #[serde(default = "default_base")]
    pub base: crate::preferences::ThemeMode,
    #[serde(default)]
    pub colors: BTreeMap<u32, u32>,
}

fn default_base() -> crate::preferences::ThemeMode {
    crate::preferences::ThemeMode::Dark
}

thread_local! {
    static ACTIVE_COLORS: RefCell<BTreeMap<u32, u32>> = RefCell::new(BTreeMap::new());
}

pub fn activate(theme: Option<&CustomTheme>) {
    ACTIVE_COLORS.with(|colors| {
        *colors.borrow_mut() = theme.map(|theme| theme.colors.clone()).unwrap_or_default();
    });
}

pub fn rgb(value: u32) -> Rgba {
    let replacement =
        ACTIVE_COLORS.with(|colors| colors.borrow().get(&value).copied().unwrap_or(value));
    gpui::rgb(replacement)
}

pub fn rgba(value: u32) -> Rgba {
    let original = gpui::rgba(value);
    let mapped = rgb(value >> 8);
    Rgba::new(
        mapped.color.red,
        mapped.color.green,
        mapped.color.blue,
        original.alpha,
    )
}

pub fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> u32 {
    let hue = hue.rem_euclid(1.) * 6.;
    let chroma = value * saturation;
    let x = chroma * (1. - (hue.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match hue as u32 {
        0 => (chroma, x, 0.),
        1 => (x, chroma, 0.),
        2 => (0., chroma, x),
        3 => (0., x, chroma),
        4 => (x, 0., chroma),
        _ => (chroma, 0., x),
    };
    let m = value - chroma;
    let byte = |v: f32| ((v + m).clamp(0., 1.) * 255.).round() as u32;
    (byte(r) << 16) | (byte(g) << 8) | byte(b)
}

pub fn rgb_to_hsv(color: u32, previous: (f32, f32, f32)) -> (f32, f32, f32) {
    let r = ((color >> 16) & 255) as f32 / 255.;
    let g = ((color >> 8) & 255) as f32 / 255.;
    let b = (color & 255) as f32 / 255.;
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    if max == 0. {
        return (previous.0, previous.1, 0.);
    }
    if delta < 0.0001 {
        return (previous.0, 0., max);
    }
    let hue = if max == r {
        ((g - b) / delta).rem_euclid(6.)
    } else if max == g {
        (b - r) / delta + 2.
    } else {
        (r - g) / delta + 4.
    };
    (hue / 6., delta / max, max)
}

pub struct ColorRole {
    pub key: u32,
    pub label: &'static str,
    pub defaults: [u32; 3], // dark, light, purple
    pub variants: &'static [u32],
}

impl ColorRole {
    pub fn default_value(&self, theme: &CustomTheme, dark: bool) -> u32 {
        let base = match theme.base {
            crate::preferences::ThemeMode::MidnightPurple => 2,
            crate::preferences::ThemeMode::Light => 1,
            crate::preferences::ThemeMode::System if !dark => 1,
            _ => 0,
        };
        self.defaults[base]
    }

    pub fn value(&self, theme: &CustomTheme, dark: bool) -> u32 {
        let original = self.default_value(theme, dark);
        theme.colors.get(&original).copied().unwrap_or(original)
    }

    pub fn set(&self, theme: &mut CustomTheme, color: u32) {
        for original in self.defaults.iter().chain(self.variants) {
            theme.colors.insert(*original, color);
        }
    }

    pub fn reset(&self, theme: &mut CustomTheme) {
        for original in self.defaults.iter().chain(self.variants) {
            theme.colors.remove(original);
        }
    }
}

pub const ROLES: &[ColorRole] = &[
    ColorRole {
        key: 1,
        label: "Fundo do app",
        defaults: [0x101214, 0xF5F6F7, 0x100D1A],
        variants: &[],
    },
    ColorRole {
        key: 2,
        label: "Barra superior",
        defaults: [0x15171A, 0xFAFAFB, 0x171222],
        variants: &[],
    },
    ColorRole {
        key: 3,
        label: "Cartões e painéis",
        defaults: [0x1B1E22, 0xFFFFFF, 0x1C172B],
        variants: &[],
    },
    ColorRole {
        key: 4,
        label: "Campos e botões",
        defaults: [0x24282D, 0xF0F1F3, 0x29213D],
        variants: &[],
    },
    ColorRole {
        key: 5,
        label: "Ao passar o mouse",
        defaults: [0x2E3339, 0xE7E9EC, 0x382D51],
        variants: &[0x30363D, 0xE1E4E8],
    },
    ColorRole {
        key: 6,
        label: "Bordas",
        defaults: [0x383D44, 0xD9DDE2, 0x473A60],
        variants: &[],
    },
    ColorRole {
        key: 7,
        label: "Texto principal",
        defaults: [0xECEEF1, 0x22252A, 0xF0EBFA],
        variants: &[],
    },
    ColorRole {
        key: 8,
        label: "Texto secundário",
        defaults: [0xA5ABB4, 0x666D77, 0xB5AAC8],
        variants: &[],
    },
    ColorRole {
        key: 9,
        label: "Destaque e botões",
        defaults: [0xE3E6EA, 0xE2E5E9, 0xD5C3F4],
        variants: &[],
    },
    ColorRole {
        key: 10,
        label: "Aba selecionada",
        defaults: [0x37434F, 0xD6DDE6, 0x503D6B],
        variants: &[],
    },
];
