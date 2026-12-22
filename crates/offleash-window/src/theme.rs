use std::rc::Rc;

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeSet};

const THEME_FILE: &str = include_str!("../assets/themes/offleash-dark.json");

pub fn apply(cx: &mut App) {
    let themes: ThemeSet = serde_json::from_str(THEME_FILE).expect("the theme file is valid");

    Theme::update(cx, |theme| {
        for config in themes.themes {
            theme.apply_config(&Rc::new(config));
        }
    });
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
