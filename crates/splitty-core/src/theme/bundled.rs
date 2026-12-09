//! Compile-time bundled themes (dark, light, classic, retro).
//!
//! Each theme is embedded as a TOML string via `include_str!` and parsed on first access.

use super::types::ThemeFile;

const SPLITTY_GLASS_TOML: &str = include_str!("bundled/splitty-glass.toml");
const SPLITTY_GLASS_LIGHT_TOML: &str = include_str!("bundled/splitty-glass-light.toml");
const SPLITTY_STUDIO_TOML: &str = include_str!("bundled/splitty-studio.toml");
const SPLITTY_STUDIO_LIGHT_TOML: &str = include_str!("bundled/splitty-studio-light.toml");
const SPLITTY_MICA_TOML: &str = include_str!("bundled/splitty-mica.toml");
const SPLITTY_MICA_LIGHT_TOML: &str = include_str!("bundled/splitty-mica-light.toml");
const SPLITTY_SALON_TOML: &str = include_str!("bundled/splitty-salon.toml");
const SPLITTY_SALON_LIGHT_TOML: &str = include_str!("bundled/splitty-salon-light.toml");
const SPLITTY_SALON_TEAL_TOML: &str = include_str!("bundled/splitty-salon-teal.toml");
const SPLITTY_SALON_TEAL_LIGHT_TOML: &str = include_str!("bundled/splitty-salon-teal-light.toml");
const SPLITTY_DARK_TOML: &str = include_str!("bundled/splitty-dark.toml");
const SPLITTY_LIGHT_TOML: &str = include_str!("bundled/splitty-light.toml");
const SPLITTY_CLASSIC_TOML: &str = include_str!("bundled/splitty-classic.toml");
const SPLITTY_CLASSIC_LIGHT_TOML: &str = include_str!("bundled/splitty-classic-light.toml");
const SPLITTY_RETRO_TOML: &str = include_str!("bundled/splitty-retro.toml");
const SPLITTY_AURORA_TOML: &str = include_str!("bundled/splitty-aurora.toml");
const SPLITTY_NEON_TOML: &str = include_str!("bundled/splitty-neon.toml");
const SPLITTY_COZY_TOML: &str = include_str!("bundled/splitty-cozy.toml");
const SPLITTY_LIGHT_GRAY_TOML: &str = include_str!("bundled/splitty-light-gray.toml");
const SPLITTY_CLASSIC_DARK_GRAY_TOML: &str = include_str!("bundled/splitty-classic-dark-gray.toml");
const SPLITTY_CLASSIC_LIGHT_GRAY_TOML: &str =
    include_str!("bundled/splitty-classic-light-gray.toml");
const ADWAITA_DARK_TOML: &str = include_str!("bundled/adwaita-dark.toml");
const ADWAITA_LIGHT_TOML: &str = include_str!("bundled/adwaita-light.toml");

pub fn splitty_glass() -> ThemeFile {
    toml::from_str(SPLITTY_GLASS_TOML).expect("bundled splitty-glass.toml is valid")
}

pub fn splitty_glass_light() -> ThemeFile {
    toml::from_str(SPLITTY_GLASS_LIGHT_TOML).expect("bundled splitty-glass-light.toml is valid")
}

pub fn splitty_studio() -> ThemeFile {
    toml::from_str(SPLITTY_STUDIO_TOML).expect("bundled splitty-studio.toml is valid")
}

pub fn splitty_studio_light() -> ThemeFile {
    toml::from_str(SPLITTY_STUDIO_LIGHT_TOML).expect("bundled splitty-studio-light.toml is valid")
}

pub fn splitty_mica() -> ThemeFile {
    toml::from_str(SPLITTY_MICA_TOML).expect("bundled splitty-mica.toml is valid")
}

pub fn splitty_mica_light() -> ThemeFile {
    toml::from_str(SPLITTY_MICA_LIGHT_TOML).expect("bundled splitty-mica-light.toml is valid")
}

pub fn splitty_salon() -> ThemeFile {
    toml::from_str(SPLITTY_SALON_TOML).expect("bundled splitty-salon.toml is valid")
}

pub fn splitty_salon_light() -> ThemeFile {
    toml::from_str(SPLITTY_SALON_LIGHT_TOML).expect("bundled splitty-salon-light.toml is valid")
}

pub fn splitty_salon_teal() -> ThemeFile {
    toml::from_str(SPLITTY_SALON_TEAL_TOML).expect("bundled splitty-salon-teal.toml is valid")
}

pub fn splitty_salon_teal_light() -> ThemeFile {
    toml::from_str(SPLITTY_SALON_TEAL_LIGHT_TOML)
        .expect("bundled splitty-salon-teal-light.toml is valid")
}

pub fn splitty_dark() -> ThemeFile {
    toml::from_str(SPLITTY_DARK_TOML).expect("bundled splitty-dark.toml is valid")
}

pub fn splitty_light() -> ThemeFile {
    toml::from_str(SPLITTY_LIGHT_TOML).expect("bundled splitty-light.toml is valid")
}

pub fn splitty_classic() -> ThemeFile {
    toml::from_str(SPLITTY_CLASSIC_TOML).expect("bundled splitty-classic.toml is valid")
}

pub fn splitty_classic_light() -> ThemeFile {
    toml::from_str(SPLITTY_CLASSIC_LIGHT_TOML).expect("bundled splitty-classic-light.toml is valid")
}

pub fn splitty_retro() -> ThemeFile {
    toml::from_str(SPLITTY_RETRO_TOML).expect("bundled splitty-retro.toml is valid")
}

pub fn splitty_aurora() -> ThemeFile {
    toml::from_str(SPLITTY_AURORA_TOML).expect("bundled splitty-aurora.toml is valid")
}

pub fn splitty_neon() -> ThemeFile {
    toml::from_str(SPLITTY_NEON_TOML).expect("bundled splitty-neon.toml is valid")
}

pub fn splitty_cozy() -> ThemeFile {
    toml::from_str(SPLITTY_COZY_TOML).expect("bundled splitty-cozy.toml is valid")
}

pub fn splitty_light_gray() -> ThemeFile {
    toml::from_str(SPLITTY_LIGHT_GRAY_TOML).expect("bundled splitty-light-gray.toml is valid")
}

pub fn splitty_classic_dark_gray() -> ThemeFile {
    toml::from_str(SPLITTY_CLASSIC_DARK_GRAY_TOML)
        .expect("bundled splitty-classic-dark-gray.toml is valid")
}

pub fn splitty_classic_light_gray() -> ThemeFile {
    toml::from_str(SPLITTY_CLASSIC_LIGHT_GRAY_TOML)
        .expect("bundled splitty-classic-light-gray.toml is valid")
}

pub fn adwaita_dark() -> ThemeFile {
    toml::from_str(ADWAITA_DARK_TOML).expect("bundled adwaita-dark.toml is valid")
}

pub fn adwaita_light() -> ThemeFile {
    toml::from_str(ADWAITA_LIGHT_TOML).expect("bundled adwaita-light.toml is valid")
}

pub fn bundled_theme(name: &str) -> Option<ThemeFile> {
    match name {
        "splitty-glass" => Some(splitty_glass()),
        "splitty-glass-light" => Some(splitty_glass_light()),
        "splitty-studio" => Some(splitty_studio()),
        "splitty-studio-light" => Some(splitty_studio_light()),
        "splitty-mica" => Some(splitty_mica()),
        "splitty-mica-light" => Some(splitty_mica_light()),
        "splitty-salon" => Some(splitty_salon()),
        "splitty-salon-light" => Some(splitty_salon_light()),
        "splitty-salon-teal" => Some(splitty_salon_teal()),
        "splitty-salon-teal-light" => Some(splitty_salon_teal_light()),
        "splitty-dark" => Some(splitty_dark()),
        "splitty-light" => Some(splitty_light()),
        "splitty-classic" => Some(splitty_classic()),
        "splitty-classic-light" => Some(splitty_classic_light()),
        "splitty-retro" => Some(splitty_retro()),
        "splitty-aurora" => Some(splitty_aurora()),
        "splitty-neon" => Some(splitty_neon()),
        "splitty-cozy" => Some(splitty_cozy()),
        "splitty-light-gray" => Some(splitty_light_gray()),
        "splitty-classic-dark-gray" => Some(splitty_classic_dark_gray()),
        "splitty-classic-light-gray" => Some(splitty_classic_light_gray()),
        "adwaita-dark" => Some(adwaita_dark()),
        "adwaita-light" => Some(adwaita_light()),
        _ => None,
    }
}

pub fn bundled_names() -> Vec<String> {
    vec![
        "splitty-glass".into(),
        "splitty-glass-light".into(),
        "splitty-studio".into(),
        "splitty-studio-light".into(),
        "splitty-mica".into(),
        "splitty-mica-light".into(),
        "splitty-salon".into(),
        "splitty-salon-light".into(),
        "splitty-salon-teal".into(),
        "splitty-salon-teal-light".into(),
        "splitty-dark".into(),
        "splitty-light".into(),
        "splitty-classic".into(),
        "splitty-classic-light".into(),
        "splitty-retro".into(),
        "splitty-aurora".into(),
        "splitty-neon".into(),
        "splitty-cozy".into(),
        "splitty-light-gray".into(),
        "splitty-classic-dark-gray".into(),
        "splitty-classic-light-gray".into(),
        "adwaita-dark".into(),
        "adwaita-light".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bundled_glass_parses() {
        let (dark, light) = (splitty_glass(), splitty_glass_light());
        assert_eq!(dark.name, "Splitty Glass");
        assert_eq!(dark.palette.accent, "#82aaff");
        assert_eq!(light.name, "Splitty Glass Light");
        assert_eq!(light.palette.accent, "#2f6feb");
        for name in [
            "splitty-glass",
            "splitty-glass-light",
            "splitty-studio",
            "splitty-studio-light",
            "splitty-mica",
            "splitty-mica-light",
        ] {
            assert!(bundled_theme(name).is_some(), "{name}");
            assert!(bundled_names().iter().any(|listed| listed == name));
        }
    }

    #[test]
    fn test_bundled_dark_parses() {
        let theme = splitty_dark();
        assert_eq!(theme.name, "Splitty Modern");
        assert_eq!(theme.palette.gray_900, "#0f0f0f");
        assert_eq!(theme.palette.accent, "#63a0ff");
    }

    #[test]
    fn test_bundled_salon_parses() {
        let (dark, light) = (splitty_salon(), splitty_salon_light());
        assert_eq!(dark.name, "Splitty Salon");
        assert_eq!(dark.palette.accent, "#cfa55b");
        assert_eq!(light.name, "Splitty Salon Light");
        assert_eq!(light.palette.accent, "#367679");
        // Both name their terminal colors. Their grays are neutral: the dark
        // one's background is not black, the light one's not white.
        assert_eq!(
            dark.terminal.get("blue").map(String::as_str),
            Some("#86aed0")
        );
        assert_eq!(dark.terminal.get("bg").map(String::as_str), Some("#202020"));
        assert_eq!(
            light.terminal.get("bg").map(String::as_str),
            Some("#dddddd")
        );

        // The Teal pair keeps the grays that lean to teal, and a light
        // counterpart on a warm paper tone.
        let (teal, paper) = (splitty_salon_teal(), splitty_salon_teal_light());
        assert_eq!(teal.name, "Splitty Salon Teal");
        assert_eq!(teal.terminal.get("bg").map(String::as_str), Some("#1a2120"));
        assert_eq!(paper.name, "Splitty Salon Teal Light");
        assert_eq!(
            paper.terminal.get("bg").map(String::as_str),
            Some("#e6dcca")
        );
        for name in ["splitty-salon-teal", "splitty-salon-teal-light"] {
            assert!(bundled_theme(name).is_some(), "{name}");
            assert!(bundled_names().iter().any(|listed| listed == name));
        }
    }

    #[test]
    fn test_bundled_light_parses() {
        let theme = splitty_light();
        assert_eq!(theme.name, "Splitty Modern Light");
        assert_eq!(theme.palette.gray_0, "#f0f0f0");
    }

    #[test]
    fn test_bundled_aurora_parses() {
        let theme = splitty_aurora();
        assert_eq!(theme.name, "Splitty Aurora");
        assert_eq!(theme.palette.accent, "#a78bfa");
    }

    #[test]
    fn test_bundled_neon_parses() {
        let theme = splitty_neon();
        assert_eq!(theme.name, "Splitty Neon");
        assert_eq!(theme.palette.accent, "#ff2d95");
    }

    #[test]
    fn test_bundled_retro_parses() {
        let theme = splitty_retro();
        assert_eq!(theme.name, "Splitty Retro");
        assert!(!theme.terminal.is_empty());
    }

    #[test]
    fn test_bundled_lookup() {
        assert!(bundled_theme("splitty-dark").is_some());
        assert!(bundled_theme("splitty-light").is_some());
        assert!(bundled_theme("splitty-aurora").is_some());
        assert!(bundled_theme("splitty-neon").is_some());
        assert!(bundled_theme("nonexistent").is_none());
    }
}
