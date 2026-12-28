//! What the user points at in a page: a button, a list to choose from, or selected text.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::rendering::web::live::{Input, LivePage, Spot};

const FUNCTIONS: &str = include_str!("page.js");

/// How to find something again, also in the other version. It only means something to `page.js`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Target(Value);

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Pointed {
    pub target: Target,
    /// Null for anything but a list to choose from. The browser draws the list outside of the page, so nobody sees it.
    pub choices: Option<Choices>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Choices {
    /// Below what the user clicked.
    pub spot: Spot,
    pub options: Vec<Choice>,
    /// The place in `options`. Below zero when nothing is chosen.
    pub chosen: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Choice {
    pub text: String,
    pub can_be_chosen: bool,
}

/// Calls a function of `page.js`.
pub(super) fn script_for(function: &str, arguments: &[Value]) -> String {
    let arguments: Vec<String> = arguments.iter().map(Value::to_string).collect();
    format!("{}.{function}({})", FUNCTIONS.trim(), arguments.join(", "))
}

impl LivePage {
    /// Tells what is there. A list to choose from is not pressed, because the user chooses from `choices`.
    pub fn press(&self, spot: Spot, clicks: usize) -> Option<Pointed> {
        let pointed: Option<Pointed> = self.call("pointAt", &[json!(spot.x), json!(spot.y)]);
        let has_choices = pointed.as_ref().is_some_and(|one| one.choices.is_some());
        if !has_choices {
            self.send(&Input::Press(spot, clicks));
        }
        pointed
    }

    /// Clicks on the same thing. False when it is not here.
    pub fn click_on(&self, target: &Target) -> bool {
        let Some(spot) = self.call("spotOf", &[json!(target)]) else {
            return false;
        };
        self.send(&Input::Press(spot, 1));
        self.send(&Input::Release(spot, 1));
        true
    }

    /// What is there, to read, such as `<button id="buy">Buy`. Empty for the page itself.
    pub fn describe(&self, spot: Spot) -> String {
        self.call("describeAt", &[json!(spot.x), json!(spot.y)])
            .unwrap_or_default()
    }

    /// False when there is no such choice here.
    pub fn choose(&self, target: &Target, text: &str) -> bool {
        self.call("choose", &[json!(target), json!(text)])
            .unwrap_or_default()
    }

    /// Empty when nothing is selected. A password stays in the page.
    pub fn selected_text(&self) -> String {
        self.call("selectedText", &[]).unwrap_or_default()
    }

    /// Null when the page has no answer, such as while it is loading.
    fn call<T: DeserializeOwned>(&self, function: &str, arguments: &[Value]) -> Option<T> {
        let asked = json!({ "expression": script_for(function, arguments), "returnByValue": true });
        let mut answer = self.ask("Runtime.evaluate", asked).ok()?;
        serde_json::from_value(answer["result"]["value"].take()).ok()
    }
}
