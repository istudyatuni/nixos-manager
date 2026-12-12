use fluent_bundle::FluentArgs;
use iced::{
    Center, Color, Element, Fill, Font, Left, Padding, Shrink,
    widget::{button, column, container, responsive, row, scrollable, text, text_editor},
};
use std::{borrow::Cow, path::Path};

use crate::{
    attic::{ExpirationWarning, Metadata},
    git,
    i18n::I18n,
    rebuild,
    store_clean::Operation,
    ui::{
        components::{checkbox, icon, menu, popup, selectable_text},
        style::{buttons, colors, containers, spacing},
    },
};

mod journal;
mod selection;

pub(crate) use journal::{history::deletion_confirmation, rebuild_status};
pub use selection::State;

const CARD_WIDTH: f32 = 560.0;
const OUTPUT_WIDTH: f32 = CARD_WIDTH * 2.0;
const COMPACT_WIDTH: f32 = 520.0;
const COMPACT_HEIGHT: f32 = 460.0;
const COMPACT_JOURNAL_HEIGHT: f32 = 300.0;

#[derive(Clone)]
pub enum Message {
    SetBoot(bool),
    SetActivate(bool),
    Download,
    Rebuild,
    OpenActionsMenu,
    CloseActionsMenu,
    OpenBuildHistory,
    OpenStoreMaintenance,
    OpenExternalConfig,
    InterruptRebuild,
    InterruptStore(Operation),
    ToggleJournal,
    SearchJournal(SearchAction),
    OpenJournalHistory,
    DismissJournalHistory,
    SelectJournalHistory(usize),
    CloseArchivedJournal,
    CopyJournal,
    ClearJournal,
    DeleteArchivedJournal,
    SelectText(selection::Target, text_editor::Action),
}

#[derive(Clone)]
pub enum SearchAction {
    Open,
    Close,
    Query(String),
    Previous,
    Next,
}

pub enum DownloadStatus {
    Idle,
    Running,
    Finished(Result<git::DownloadChange, git::Error>),
}

impl DownloadStatus {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }
}

pub struct Repository<'a> {
    pub path: Cow<'a, Path>,
    pub git_available: bool,
    pub rebuild_tools: rebuild::Tools,
    pub working_copy: &'a git::WorkingCopy,
    pub steps: rebuild::Steps,
    pub needs_build: bool,
    pub busy: bool,
    pub actions_available: bool,
    pub download: &'a DownloadStatus,
}

pub enum CacheNotice<'a> {
    LoadError,
    Expiration(&'a Metadata, ExpirationWarning),
}

impl CacheNotice<'_> {
    fn view<'a>(&self, i18n: &I18n) -> Element<'a, Message> {
        let message = match self {
            Self::LoadError => i18n.text("overview-cache-load-error"),
            Self::Expiration(metadata, warning) => {
                let mut args = FluentArgs::new();
                args.set("cache", metadata.cache_name.as_str());
                args.set("date", metadata.expiration_rfc3339());
                let key = match warning {
                    ExpirationWarning::Expired => "overview-cache-expired",
                    ExpirationWarning::Expiring => "overview-cache-expiring",
                };
                i18n.with_args(key, &args)
            }
        };
        container(text(message).size(14).color(colors::WARNING))
            .width(Fill)
            .max_width(CARD_WIDTH)
            .padding(spacing::LG)
            .style(containers::card)
            .into()
    }
}

pub struct Journal<'a> {
    pub rebuild: Option<&'a rebuild::Run>,
    pub interrupt: Option<Interrupt>,
}

pub struct Interrupt {
    pub action: Message,
    pub pending: bool,
}

pub fn view<'a>(
    i18n: &'a I18n,
    repository: Option<Repository<'a>>,
    loading: bool,
    load_error: bool,
    cache_notice: Option<CacheNotice<'a>>,
    journal: Journal<'a>,
    state: &'a State,
) -> Element<'a, Message> {
    responsive(move |size| {
        let short = size.height < COMPACT_HEIGHT;
        let (status, journal_run) = match journal.rebuild {
            Some(run) if run.failed() => (
                Some(selectable_text::centered(
                    &state.rebuild_error,
                    Font::DEFAULT,
                    14,
                    colors::DANGER,
                    |action| Message::SelectText(selection::Target::RebuildError, action),
                )),
                None,
            ),
            Some(run) if run.succeeded() => {
                let (message, color) = journal::rebuild_status(i18n, run);
                (
                    Some(text(message).size(14).color(color).align_x(Center).into()),
                    None,
                )
            }
            _ => (
                repository
                    .as_ref()
                    .and_then(|repo| download_status(i18n, repo.download, state)),
                journal.rebuild,
            ),
        };
        let controls = controls(
            i18n,
            repository.as_ref(),
            loading,
            load_error,
            state,
            status,
        );
        let controls = container(controls).width(Fill).max_width(CARD_WIDTH);
        let mut journal = container(journal::view(
            i18n,
            journal_run,
            journal.interrupt.as_ref(),
            state,
            size.width < COMPACT_WIDTH,
        ))
        .width(Fill)
        .max_width(OUTPUT_WIDTH);
        if short {
            journal = journal.max_height(COMPACT_JOURNAL_HEIGHT);
        }

        let page = container(
            column![]
                .push(cache_notice.as_ref().map(|notice| notice.view(i18n)))
                .push(controls)
                .push(journal)
                .width(Fill)
                .spacing(spacing::LG)
                .align_x(Center),
        )
        .padding(Padding {
            bottom: spacing::LG,
            ..spacing::PAGE_PADDING.into()
        })
        .width(Fill);

        if short {
            scrollable(page).height(Fill).into()
        } else {
            page.height(Fill).into()
        }
    })
    .into()
}

fn controls<'a>(
    i18n: &I18n,
    repository: Option<&Repository<'_>>,
    loading: bool,
    load_error: bool,
    state: &'a State,
    status: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    match repository {
        Some(repository) => configured(i18n, repository, state, status),
        None => {
            let prompt = if loading {
                "app-loading-settings"
            } else {
                "overview-unconfigured"
            };
            let mut content = column![text(i18n.text(prompt)).align_x(Center)]
                .spacing(spacing::LG)
                .align_x(Center);

            if load_error {
                content = content.push(
                    text(i18n.text("app-settings-load-error"))
                        .size(14)
                        .color(colors::DANGER)
                        .align_x(Center),
                );
            }
            container(content.push(status)).center_x(Fill).into()
        }
    }
}

fn actions_menu<'a>(
    i18n: &I18n,
    state: &State,
    repository: &Repository<'_>,
) -> Element<'a, Message> {
    let enabled = repository.actions_available;
    let open = state.actions_menu_open && enabled;
    let trigger = button(
        icon::menu()
            .size(18)
            .width(Fill)
            .height(Fill)
            .align_x(Center)
            .align_y(Center),
    )
    .width(36)
    .height(36)
    .padding(0)
    .style(move |theme, status| buttons::menu_trigger(theme, status, open))
    .on_press_maybe(enabled.then_some(Message::OpenActionsMenu));
    let panel = open.then(|| {
        menu::panel([
            (
                i18n.text("history-title"),
                (!repository.busy).then_some(Message::OpenBuildHistory),
            ),
            (
                i18n.text("store-maintenance-title"),
                Some(Message::OpenStoreMaintenance),
            ),
            (
                i18n.text("external-title"),
                Some(Message::OpenExternalConfig),
            ),
        ])
    });
    popup::on_click(trigger, panel, Message::CloseActionsMenu, Left)
}

fn configured<'a>(
    i18n: &I18n,
    repository: &Repository<'_>,
    state: &'a State,
    status: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut args = FluentArgs::new();
    args.set("path", repository.path.to_string_lossy());
    let working_copy_color = if repository.working_copy.has_local_changes {
        colors::WARNING
    } else {
        colors::TEXT_MUTED
    };
    let location = column![
        text(i18n.with_args("overview-repository", &args))
            .wrapping(text::Wrapping::WordOrGlyph)
            .align_x(Center),
        state.working_copy.view(working_copy_color, |action| {
            Message::SelectText(selection::Target::WorkingCopy, action)
        }),
        state.pending_checkout.as_ref().map(|label| {
            label.view(colors::TEXT_MUTED, |action| {
                Message::SelectText(selection::Target::PendingCheckout, action)
            })
        }),
    ]
    .spacing(spacing::SM)
    .align_x(Center);
    let steps = repository.steps;
    let needs_build = repository.needs_build;
    let options = row![
        row![
            checkbox::view(
                steps.boot,
                i18n.text("overview-add-to-boot"),
                (!repository.busy).then_some(Message::SetBoot),
            ),
            popup::help(i18n.text("overview-add-to-boot-help")),
        ]
        .spacing(spacing::SM)
        .align_y(Center),
        checkbox::view(
            steps.activate,
            i18n.text("overview-activate"),
            (!repository.busy).then_some(Message::SetActivate),
        ),
    ]
    .spacing(spacing::XL)
    .align_y(Center)
    .wrap()
    .align_x(Center);
    let tools = repository.rebuild_tools;
    let tools_available = tools.missing(needs_build, steps).next().is_none();
    let action = if needs_build {
        "overview-build"
    } else {
        "overview-apply"
    };
    let download = row![
        actions_menu(i18n, state, repository),
        button(text(i18n.text("overview-download")).wrapping(text::Wrapping::WordOrGlyph))
            .padding([7, 12])
            .style(buttons::secondary)
            .on_press_maybe(
                (repository.git_available && !repository.busy).then_some(Message::Download),
            ),
    ]
    .spacing(spacing::MD)
    .align_y(Center);
    let actions = row![
        download,
        button(text(i18n.text(action)))
            .padding([7, 12])
            .style(buttons::primary)
            .on_press_maybe(
                (tools_available
                    && (needs_build || steps.applies())
                    && repository.working_copy.matches_revision
                    && !repository.busy)
                    .then_some(Message::Rebuild),
            ),
    ]
    .spacing(spacing::MD)
    .align_y(Center)
    .wrap()
    .align_x(Center);

    let mut content = column![location, options, actions]
        .spacing(spacing::MD)
        .width(Fill)
        .align_x(Center);

    if !repository.git_available {
        content = content.push(
            text(i18n.text("overview-git-unavailable"))
                .size(14)
                .color(colors::WARNING)
                .align_x(Center),
        );
    }
    for program in tools.missing(needs_build, steps) {
        args.set("program", program);
        content = content.push(
            text(i18n.with_args("overview-rebuild-tool-unavailable", &args))
                .size(14)
                .color(colors::WARNING)
                .wrapping(text::Wrapping::WordOrGlyph)
                .align_x(Center),
        );
    }
    if repository.git_available
        && tools_available
        && !repository.working_copy.matches_revision
        && !repository.busy
    {
        content = content.push(
            text(i18n.text("overview-rebuild-requires-revision"))
                .size(14)
                .color(colors::TEXT_MUTED)
                .align_x(Center),
        );
    }
    container(content.push(status))
        .width(Fill)
        .padding(spacing::XL)
        .style(containers::card)
        .into()
}

pub(crate) fn download_status_parts(
    download: &DownloadStatus,
) -> Option<(&'static str, Color, Option<&str>)> {
    let (key, color, detail) = match download {
        DownloadStatus::Idle => return None,
        DownloadStatus::Running => ("overview-download-running", colors::INFO, None),
        DownloadStatus::Finished(Ok(git::DownloadChange::Updated)) => {
            ("overview-download-success", colors::SUCCESS, None)
        }
        DownloadStatus::Finished(Ok(git::DownloadChange::Unchanged)) => {
            ("overview-download-unchanged", colors::TEXT, None)
        }
        DownloadStatus::Finished(Err(error)) => {
            let (key, detail) = match error {
                git::Error::Unavailable => ("overview-git-unavailable", None),
                git::Error::Path => ("overview-download-path", None),
                git::Error::NotRepository => ("overview-download-not-repository", None),
                git::Error::Origin => ("overview-download-origin", None),
                git::Error::LocalChanges => ("overview-download-local-changes", None),
                git::Error::Inspect(detail) => ("overview-download-inspect", Some(detail)),
                git::Error::Clone(detail) => ("overview-download-clone", Some(detail)),
                git::Error::Fetch(detail) => ("overview-download-fetch", Some(detail)),
                git::Error::Checkout(detail) => ("overview-download-checkout", Some(detail)),
                git::Error::Revision => ("overview-download-revision", None),
            };
            (key, colors::DANGER, detail)
        }
    };

    Some((key, color, detail.map(String::as_str)))
}

fn download_status<'a>(
    i18n: &I18n,
    download: &DownloadStatus,
    state: &'a State,
) -> Option<Element<'a, Message>> {
    let (key, color, _) = download_status_parts(download)?;
    let status = if matches!(download, DownloadStatus::Finished(Err(_))) {
        selectable_text::centered(&state.download_error, Font::DEFAULT, 14, color, |action| {
            Message::SelectText(selection::Target::DownloadError, action)
        })
    } else {
        text(i18n.text(key))
            .size(14)
            .color(color)
            .align_x(Center)
            .into()
    };
    let mut content = column![status].spacing(spacing::MD).align_x(Center);
    if !state.download_detail.is_empty() {
        content = content.push(
            container(
                scrollable(selectable_text::centered(
                    &state.download_detail,
                    Font::MONOSPACE,
                    13,
                    colors::TEXT,
                    |action| Message::SelectText(selection::Target::DownloadDetail, action),
                ))
                .height(Shrink),
            )
            .width(Fill)
            .max_height(88),
        );
    }
    Some(content.into())
}
