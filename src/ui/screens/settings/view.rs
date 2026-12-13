use fluent_bundle::FluentArgs;
use iced::{
    Center, Element, Fill,
    widget::{Column, button, column, row, scrollable, space, text},
};

use crate::{
    config::{CONFIG_DIRECTORY, RepositoryUrlError, SaveError},
    i18n::I18n,
    ui::{
        components::icon_button,
        modal,
        style::{buttons, colors, spacing},
    },
};

use super::{Message, Section, State};

impl State {
    pub fn view<'a>(&'a self, i18n: &'a I18n, operation_idle: bool) -> Element<'a, Message> {
        if let Some(dialog) = &self.removal {
            return modal::dialog(
                move || dialog.view(i18n, &self.local, self.draft.branch.trim(), operation_idle),
                dialog
                    .can_dismiss_from_backdrop()
                    .then_some(Message::BackdropPressed),
            );
        }
        modal::dialog(
            move || self.panel(i18n, operation_idle),
            self.can_dismiss_from_backdrop()
                .then_some(Message::BackdropPressed),
        )
    }

    fn panel<'a>(&'a self, i18n: &'a I18n, operation_idle: bool) -> Element<'a, Message> {
        let editing = !self.saving;
        let submit =
            (self.can_save(operation_idle) && !self.save_after_lookup).then_some(Message::Save);
        let (title, form) = match self.section {
            Section::General => (
                "app-open-settings",
                self.general_form(i18n, editing, submit.clone()),
            ),
            Section::Repository => (
                "app-settings-menu-repository",
                self.repository_form(i18n, operation_idle, editing, submit.clone()),
            ),
        };

        let mut footer = Column::new().spacing(spacing::MD);
        if let Some(error) = self.error {
            footer = footer.push(text(error_text(i18n, error)).size(14).color(colors::DANGER));
        }
        if !operation_idle {
            footer = footer.push(
                text(i18n.text("settings-operation-in-progress"))
                    .size(14)
                    .color(colors::INFO),
            );
        }

        let save_label = if self.saving {
            "settings-saving"
        } else {
            "settings-save"
        };
        let save = button(text(i18n.text(save_label)))
            .padding([7, 12])
            .style(buttons::primary)
            .on_press_maybe(submit);
        let cancel = button(text(i18n.text("settings-cancel")))
            .padding([7, 12])
            .style(buttons::secondary)
            .on_press_maybe(editing.then_some(Message::Cancel));
        let header = row![
            text(i18n.text(title)).size(22),
            space().width(Fill),
            icon_button::close(i18n.text("app-close"), editing.then_some(Message::Cancel)),
        ]
        .align_y(Center)
        .spacing(spacing::LG);
        let footer = footer.push(row![cancel, space().width(Fill), save].spacing(spacing::LG));
        column![
            header,
            scrollable(form)
                .width(Fill)
                .height(Fill)
                .spacing(spacing::MD),
            footer,
        ]
        .spacing(spacing::XL)
        .into()
    }
}

fn repository_error_hint(error: RepositoryUrlError) -> &'static str {
    match error {
        RepositoryUrlError::InvalidUrl => "settings-repository-invalid-hint",
        RepositoryUrlError::RequiresHttps => "settings-repository-https-hint",
        RepositoryUrlError::InvalidDomain => "settings-repository-domain-hint",
        RepositoryUrlError::InvalidPath => "settings-repository-path-hint",
    }
}

pub(super) fn error_text(i18n: &I18n, error: SaveError) -> String {
    match error {
        SaveError::Repository(error) => i18n.text(repository_error_hint(error)),
        SaveError::Token => i18n.text("settings-token-invalid-hint"),
        SaveError::Path => i18n.text("settings-error-path"),
        SaveError::Branch => i18n.text("settings-branch-invalid-hint"),
        SaveError::FlakeDirectory => i18n.text("settings-error-flake-directory"),
        SaveError::Write => {
            let mut args = FluentArgs::new();
            args.set("directory", format!("~/{CONFIG_DIRECTORY}"));
            i18n.with_args("settings-error-write", &args)
        }
    }
}
