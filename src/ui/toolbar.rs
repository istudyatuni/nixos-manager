use iced::{
    Center, Element, Fill, Right,
    widget::{button, container, row, space, text, tooltip},
};

use super::{
    components::{icon, menu, popup},
    style::{TOOLTIP_TEXT_SIZE, buttons, containers, spacing},
};

const GEAR_SIZE: f32 = 36.0;
const VERTICAL_PADDING: f32 = 10.0;

pub fn view<'a, Message: Clone + 'a>(
    title: String,
    sleep_inhibited: Option<String>,
    open_menu: Option<Message>,
    options: Option<[(String, Option<Message>); 3]>,
    dismiss: Message,
) -> Element<'a, Message> {
    let menu_open = options.is_some();
    let gear = button(
        icon::settings()
            .size(18)
            .width(Fill)
            .height(Fill)
            .align_x(Center)
            .align_y(Center),
    )
    .width(GEAR_SIZE)
    .height(GEAR_SIZE)
    .padding(0)
    .style(move |theme, status| buttons::menu_trigger(theme, status, menu_open))
    .on_press_maybe(open_menu);
    let settings_menu = popup::on_click(gear, options.map(menu::panel), dismiss, Right);

    let mut heading = row![text(title).size(22)]
        .align_y(Center)
        .spacing(spacing::MD);
    if let Some(hint) = sleep_inhibited {
        heading = heading.push(
            tooltip(
                icon::coffee().size(18),
                text(hint).size(TOOLTIP_TEXT_SIZE),
                tooltip::Position::Bottom,
            )
            .gap(spacing::SM)
            .style(containers::card),
        );
    }
    container(
        row![heading, space().width(Fill), settings_menu]
            .align_y(Center)
            .spacing(spacing::LG),
    )
    .padding([VERTICAL_PADDING, spacing::PAGE_PADDING])
    .width(Fill)
    .style(containers::toolbar)
    .into()
}
