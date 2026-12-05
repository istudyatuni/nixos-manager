use iced::{
    Element, Fill,
    widget::{column, container, text},
};

use crate::{
    config, rebuild,
    store_clean::Operation,
    ui::{
        modal,
        screens::{Screen, overview, store_clean::Cancellation},
        style::{colors, containers, spacing},
        toolbar,
    },
};

use super::{App, Message};

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        let dialog = match &self.screen {
            Screen::Overview => None,
            Screen::StoreMaintenance => Some(
                self.store_maintenance
                    .view(&self.i18n)
                    .map(Message::StoreMaintenance),
            ),
            Screen::BuildHistory(state) => Some(
                state
                    .view(
                        &self.i18n,
                        self.history.as_ref(),
                        self.can_activate_history(),
                        self.rebuild_tools
                            .missing(false, rebuild::Steps::ACTIVATE)
                            .next(),
                        self.rebuild_tools.missing_for_generation_removal(),
                    )
                    .map(Message::BuildHistory),
            ),
            Screen::CacheSettings(state) => Some(
                state
                    .view(&self.i18n, &self.cache)
                    .map(Message::CacheSettings),
            ),
            Screen::Settings(state) => Some(
                state
                    .view(&self.i18n, !self.is_busy())
                    .map(Message::Settings),
            ),
        };
        let layers = modal::over(self.overview_view(), dialog);
        let Some(notice) = self.operation_notice() else {
            return layers.into();
        };
        let card = container(text(notice).size(14).color(colors::INFO))
            .padding([spacing::MD, spacing::LG])
            .style(containers::card);
        layers
            .push(
                container(card)
                    .align_right(Fill)
                    .align_bottom(Fill)
                    .padding(spacing::XL),
            )
            .into()
    }

    fn operation_notice(&self) -> Option<String> {
        if let Some(run) = &self.store_maintenance.active {
            return Some(self.i18n.text(match run.operation {
                Operation::Clean => "store-clean-notice",
                Operation::Optimise => "store-optimise-notice",
                Operation::Estimate => "store-estimate-running",
            }));
        }
        let run = self.rebuild.as_ref()?;
        (run.is_running() && matches!(run.step, rebuild::Step::Build))
            .then(|| overview::rebuild_status(&self.i18n, run).0)
    }

    fn overview_view(&self) -> Element<'_, Message> {
        let repository = self.config.as_ref().and_then(|config| {
            config.repository_path().map(|path| overview::Repository {
                path: config::display_repo_path(path, self.home.as_deref()),
                git_available: self.git_available,
                rebuild_tools: self.rebuild_tools,
                working_copy: &self.working_copy,
                steps: self.steps,
                needs_build: self.current_build().is_none(),
                busy: self.is_busy(),
                actions_available: self.actions_available(),
                download: &self.download,
            })
        });
        let interrupt = if let Some(run) = &self.store_maintenance.active {
            Some(overview::Interrupt {
                action: overview::Message::InterruptStore(run.operation),
                pending: run.cancellation == Cancellation::Requested,
            })
        } else {
            self.rebuild
                .as_ref()
                .filter(|run| run.is_running())
                .map(|run| overview::Interrupt {
                    action: overview::Message::InterruptRebuild,
                    pending: run.interrupting,
                })
        };
        let content = overview::view(
            &self.i18n,
            repository,
            self.loading,
            self.load_error,
            match (&self.cache, self.cache_expiration_warning) {
                (Err(_), _) => Some(overview::CacheNotice::LoadError),
                (Ok(Some(metadata)), Some(warning)) => {
                    Some(overview::CacheNotice::Expiration(metadata, warning))
                }
                _ => None,
            },
            overview::Journal {
                rebuild: self.rebuild.as_ref(),
                interrupt,
            },
            &self.overview,
        )
        .map(Message::Overview);
        column![
            toolbar::view(
                self.title(),
                self.settings_available()
                    .then_some(Message::OpenSettingsMenu),
                self.settings_menu_open.then(|| {
                    [
                        (
                            self.i18n.text("app-settings-menu-general"),
                            Some(Message::OpenSettings),
                        ),
                        (
                            self.i18n.text("app-settings-menu-cache"),
                            Some(Message::OpenCacheSettings),
                        ),
                    ]
                }),
                Message::DismissDialog,
            ),
            content,
        ]
        .into()
    }
}
