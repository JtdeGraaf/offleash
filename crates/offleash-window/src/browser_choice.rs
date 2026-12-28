//! The browser that shows the pages of web apps, for all of them or for one app.

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{Selectable as _, Sizable as _};
use gpui_kit::{App, Div, ParentElement as _, SharedString, Styled as _, Window, div};
use offleash_core::web_apps::FoundBrowser;

/// `chosen` is as in the settings, and `any` is the text for none in particular. `id` tells the buttons apart from those of
/// another choice.
pub fn show_browser_choice(
    id: &str,
    browsers: &[FoundBrowser],
    chosen: &str,
    any: String,
    choose: impl Fn(&String, &mut Window, &mut App) + 'static,
) -> Div {
    let id_of = |name: &str| SharedString::from(format!("{id}{name}"));
    let written: Vec<String> = browsers.iter().map(|one| one.written.clone()).collect();
    let is_known = written.iter().any(|one| one == chosen);
    let any = Button::new(id_of("any browser")).label(any);
    let buttons = browsers.iter().map(|browser| {
        let button = Button::new(id_of(&format!("browser {}", browser.name)));
        let button = button.label(browser.name.clone());
        button.selected(browser.written == chosen)
    });
    let choice = ButtonGroup::new(id_of("browsers"))
        .outline()
        .small()
        .child(any.selected(!is_known))
        .children(buttons)
        .on_click(move |clicked: &Vec<usize>, window, cx| {
            let Some(place) = clicked.first() else {
                return;
            };
            // The first button is for any of them.
            let browser = place.checked_sub(1).map(|place| written[place].clone());
            choose(&browser.unwrap_or_default(), window, cx);
        });
    div().flex().child(choice)
}
