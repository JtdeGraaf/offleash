use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeSet};
use gpui_kit::{App, SharedString, font};
use serde::Deserialize;

const THEME_FILE: &str = include_str!("../assets/themes/offleash-dark.json");
const FONT_FILE: &str = include_str!("../assets/themes/fonts.json");
/// What GPUI calls the font of the system.
const SYSTEM_FONT: &str = ".SystemUIFont";
/// GPUI gives another font instead of one that is not there.
const NO_SUCH_FONT: &str = "no such font";

/// The first one that is on this PC is used.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fonts {
    text: Vec<String>,
    code: Vec<String>,
}

pub fn apply(cx: &mut App) {
    let themes: ThemeSet = serde_json::from_str(THEME_FILE).expect("the theme file is valid");
    let fonts: Fonts = serde_json::from_str(FONT_FILE).expect("the font file is valid");
    let text_font = find_font(&fonts.text, |name| is_installed(name, cx));
    let code_font = find_font(&fonts.code, |name| is_installed(name, cx));

    Theme::update(cx, |theme| {
        for config in themes.themes {
            theme.apply_config(&Rc::new(config));
        }
        theme.font_family = text_font;
        theme.mono_font_family = code_font;
    });
}

fn find_font(names: &[String], is_installed: impl Fn(&str) -> bool) -> SharedString {
    let found = names.iter().find(|name| is_installed(name));
    found.map_or(SYSTEM_FONT.into(), |name| name.clone().into())
}

fn is_installed(name: &str, cx: &App) -> bool {
    let fonts = cx.text_system();
    fonts.resolve_font(&font(name.to_owned())) != fonts.resolve_font(&font(NO_SUCH_FONT))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::try_parse_color;
    use serde_json::Value;

    use super::*;

    // GPUI Kit skips names it doesn't know and colours it can't read, so a typo would go unnoticed.
    #[test]
    fn every_setting_in_the_theme_file_is_known() {
        let written: Value = serde_json::from_str(THEME_FILE).unwrap();
        let themes: ThemeSet = serde_json::from_str(THEME_FILE).unwrap();
        let understood = serde_json::to_value(&themes).unwrap();

        assert_eq!(names_missing_from(&understood, &written, ""), [""; 0]);
    }

    #[test]
    fn every_colour_in_the_theme_file_is_readable() {
        let written: Value = serde_json::from_str(THEME_FILE).unwrap();

        for theme in written["themes"].as_array().unwrap() {
            for (name, colour) in theme["colors"].as_object().unwrap() {
                assert!(try_parse_color(colour.as_str().unwrap()).is_ok(), "{name}");
            }
        }
    }

    #[test]
    fn the_first_font_on_this_pc_is_used() {
        let names = ["Cascadia Mono", "Ubuntu Mono", "Noto Sans Mono"].map(str::to_owned);

        assert_eq!(
            find_font(&names, |name| name != "Cascadia Mono"),
            "Ubuntu Mono"
        );
        assert_eq!(find_font(&names, |_| false), SYSTEM_FONT);
    }

    fn names_missing_from(understood: &Value, written: &Value, path: &str) -> Vec<String> {
        match written {
            Value::Object(fields) => fields
                .iter()
                .flat_map(|(name, value)| {
                    let field_path = format!("{path}/{name}");
                    match understood.get(name) {
                        Some(known) if !known.is_null() => {
                            names_missing_from(known, value, &field_path)
                        }
                        _ => vec![field_path],
                    }
                })
                .collect(),
            Value::Array(entries) => entries
                .iter()
                .enumerate()
                .flat_map(|(index, value)| {
                    names_missing_from(&understood[index], value, &format!("{path}/{index}"))
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}
