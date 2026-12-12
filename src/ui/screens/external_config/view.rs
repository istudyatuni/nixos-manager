use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill, Font, Right, padding,
    widget::{Column, Text, button, column, container, pick_list, row, scrollable, space, text},
};

use super::{Message, State};
use crate::{
    external_config::env::Field,
    i18n::I18n,
    ui::{
        components::{icon, icon_button, menu, popup, text_input::text_input},
        modal,
        style::{buttons, colors, containers, pick_lists, spacing},
    },
};

impl State {
    pub fn view<'a>(&'a self, i18n: &'a I18n, scale: f32) -> Element<'a, Message> {
        modal::dialog_with_width(
            720.0,
            move || {
                if self.confirm.is_some() {
                    return column![
                        text(i18n.text("external-discard-title")).size(20),
                        row![
                            button(text(i18n.text("external-keep")))
                                .style(buttons::secondary)
                                .on_press(Message::Keep),
                            button(text(i18n.text("external-discard")))
                                .style(buttons::danger)
                                .on_press(Message::Discard),
                        ]
                        .spacing(spacing::MD)
                    ]
                    .spacing(spacing::XL)
                    .into();
                }
                self.form(i18n, scale)
            },
            (!self.busy && !self.dirty() && self.confirm.is_none()).then_some(Message::Cancel),
        )
    }

    fn form<'a>(&'a self, i18n: &'a I18n, scale: f32) -> Element<'a, Message> {
        let idle = !self.busy;
        let open = (idle && !self.path.is_empty()).then(|| Message::Open(self.path.clone()));
        let path = text_input(&i18n.text("external-path-hint"), &self.path)
            .on_input_maybe(idle.then_some(Message::Path))
            .on_submit_maybe(open.clone());
        let select = pick_list(["env"], Some("env"), |_| Message::SelectEnv)
            .handle(icon::pick_list_handle())
            .style(pick_lists::field)
            .menu_style(pick_lists::menu);
        let browse = path_button(
            scale,
            icon::folder_open(),
            i18n.text("external-browse"),
            idle.then_some(Message::Browse),
        );
        let file_action =
            if self.file.is_some() && (self.path == self.opened || self.path.is_empty()) {
                path_button(
                    scale,
                    icon::close(),
                    i18n.text("external-close-file"),
                    idle.then_some(Message::CloseFile),
                )
            } else {
                path_button(scale, icon::check(), i18n.text("external-open"), open)
            };
        let header = row![
            text(i18n.text("external-title")).size(22),
            space().width(Fill),
            text(i18n.text("external-type")),
            select
        ]
        .align_y(Center)
        .spacing(spacing::MD);
        let mut body = Column::new().spacing(spacing::SM);
        if let Some(file) = &self.file {
            let store = file
                .original
                .target
                .starts_with(nixos_manager_apply_protocol::STORE);
            if store {
                body = body.push(text(i18n.text("external-managed")).color(colors::WARNING));
            } else if file.original.contents.is_none() {
                body = body.push(text(i18n.text("external-new")).color(colors::INFO));
            }
            match &file.document {
                Ok(doc) => {
                    let errors = doc.errors();
                    let editable = self.editable();
                    for (i, entry) in doc.entries() {
                        let error = errors.get(&i);
                        body = body.push(entry_row(
                            i18n,
                            i,
                            &entry.name,
                            &entry.value,
                            editable,
                            true,
                            error.copied(),
                        ));
                        if let Some(error) = error {
                            body = body.push(text(i18n.text(error)).size(13).color(colors::DANGER));
                        }
                    }
                    if !store {
                        body = body.push(entry_row(
                            i18n,
                            doc.next_index(),
                            "",
                            "",
                            editable,
                            false,
                            None,
                        ));
                    }
                }
                Err(line) => {
                    let mut args = FluentArgs::new();
                    args.set("line", *line as i64);
                    body = body
                        .push(
                            text(i18n.with_args("external-unsupported", &args))
                                .color(colors::WARNING),
                        )
                        .push(
                            text(file.original.contents.as_deref().unwrap_or_default())
                                .font(Font::MONOSPACE),
                        );
                }
            }
        }
        let cancel = button(text(i18n.text("settings-cancel")))
            .style(buttons::secondary)
            .on_press_maybe(idle.then_some(Message::Cancel));
        let save = button(text(i18n.text("settings-save")))
            .style(buttons::primary)
            .on_press_maybe(self.can_save().then_some(Message::Save));
        column![
            header,
            text(i18n.text("external-path")),
            row![path, self.history_menu(i18n, scale), browse, file_action]
                .align_y(Center)
                .spacing(spacing::SM),
            scrollable(body).height(Fill),
        ]
        .push(
            self.error
                .map(|key| text(i18n.text(key)).size(14).color(colors::WARNING)),
        )
        .push(row![space().width(Fill), cancel, save].spacing(spacing::MD))
        .spacing(spacing::MD)
        .into()
    }

    fn history_menu<'a>(&'a self, i18n: &'a I18n, scale: f32) -> Element<'a, Message> {
        let trigger = path_button(
            scale,
            icon::chevron_down(),
            i18n.text("external-history"),
            (!self.busy && !self.recent.is_empty()).then_some(Message::History(!self.history_open)),
        );
        let panel = self.history_open.then(|| {
            let items = Column::with_children(self.recent.iter().map(|path| {
                row![
                    menu::item(
                        text(path).size(14),
                        Some(Message::Open(path.clone())),
                        false
                    ),
                    icon_button::view(
                        icon::trash(),
                        i18n.text("external-forget"),
                        Some(Message::Forget(path.clone())),
                        buttons::bare
                    )
                ]
                .align_y(Center)
                .into()
            }));
            container(scrollable(items).height(iced::Length::Shrink))
                .max_width(360)
                .width(Fill)
                .max_height(200)
                .padding(spacing::SM)
                .style(containers::card)
                .into()
        });
        popup::on_click_below(trigger, panel, Message::History(false), Right)
    }
}

// the fix is local to the path buttons, but pixel rounding can shift Lucide icons
// vertically in buttons on other screens too
fn path_button<'a>(
    scale: f32,
    icon: Text<'a>,
    label: String,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    const ICON_SIZE: f32 = 16.0;
    // keep half-pixel ties stable when the logical coordinates are converted back to pixels
    const ROUNDING_MARGIN: f32 = 1.0 / 512.0;
    // an even pixel line box and a half-pixel offset round the glyph to the button center
    let line_height = 2.0 * (ICON_SIZE * scale / 2.0).round() / scale;
    let glyph = container(icon.size(ICON_SIZE).line_height(iced::Pixels(line_height)))
        .padding(padding::top((1.0 + ROUNDING_MARGIN) / scale));
    icon_button::view(glyph, label, on_press, buttons::secondary)
}

fn entry_row<'a>(
    i18n: &I18n,
    i: usize,
    name: &str,
    value: &str,
    editable: bool,
    existing: bool,
    error: Option<&str>,
) -> Element<'a, Message> {
    let name = text_input(&i18n.text("external-name"), name)
        .width(iced::Length::FillPortion(2))
        .invalid(error.is_some() && error != Some("external-invalid-value"))
        .on_input_maybe(editable.then_some(move |s| Message::Edit(i, Field::Name, s)));
    let value = text_input(&i18n.text("external-value"), value)
        .width(iced::Length::FillPortion(3))
        .invalid(error == Some("external-invalid-value"))
        .on_input_maybe(editable.then_some(move |s| Message::Edit(i, Field::Value, s)));
    let remove = if existing {
        icon_button::view(
            icon::trash(),
            i18n.text("external-remove"),
            editable.then_some(Message::Remove(i)),
            buttons::bare,
        )
    } else {
        space().width(icon_button::SIZE).into()
    };
    row![name, value, remove]
        .align_y(Center)
        .spacing(spacing::SM)
        .into()
}
