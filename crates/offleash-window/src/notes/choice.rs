//! A button that shows what is chosen, with a menu of everything there is to choose.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::{Context, IntoElement};

pub(super) fn show_choice<View: 'static, Choice: Clone + PartialEq + 'static>(
    id: &'static str,
    choices: Vec<(String, Choice)>,
    chosen: &Choice,
    choose: fn(&mut View, Choice, &mut Context<View>),
    cx: &Context<View>,
) -> impl IntoElement + use<View, Choice> {
    let shown = choices.iter().find(|(_, choice)| choice == chosen);
    let shown = shown.map(|(text, _)| text.clone()).unwrap_or_default();
    let (chosen, view) = (chosen.clone(), cx.weak_entity());
    Button::new(id)
        .outline()
        .small()
        .label(shown)
        .dropdown_caret(true)
        .dropdown_menu(move |menu, _, _| {
            choices.iter().fold(menu, |menu, (text, choice)| {
                let (view, is_chosen) = (view.clone(), *choice == chosen);
                let choice = choice.clone();
                let item = PopupMenuItem::new(text.clone()).checked(is_chosen);
                menu.item(item.on_click(move |_, _, cx| {
                    let choice = choice.clone();
                    // The view can be closed by now.
                    let _ = view.update(cx, |view, cx| choose(view, choice, cx));
                }))
            })
        })
}
