use iced::{Task, window};
use nixos_manager_apply_protocol::config_file::Replacement;

use super::{App, Message};
use crate::{
    external_config::{self, history, picker},
    ui::screens::{
        Screen,
        external_config::{Message as Editor, State, Target},
    },
};

impl App {
    pub(super) fn open_external_config(&mut self) -> Task<Message> {
        self.overview.actions_menu_open = false;
        self.settings_menu_open = false;
        self.screen = Screen::ExternalConfig(Box::new(State {
            busy: true,
            ..State::default()
        }));
        history_task(history::list)
    }

    pub(super) fn close_external_window(&mut self, id: window::Id) -> Task<Message> {
        if let Screen::ExternalConfig(state) = &mut self.screen
            && state.busy
        {
            state.deferred_close = Some(id);
            return Task::none();
        }
        self.request_external_target(Target::Window(id))
    }

    fn request_external_target(&mut self, target: Target) -> Task<Message> {
        let Screen::ExternalConfig(state) = &mut self.screen else {
            return Task::none();
        };
        state.history_open = false;
        if state.dirty() {
            state.confirm = Some(target);
            return Task::none();
        }
        self.external_target(target)
    }

    fn external_target(&mut self, target: Target) -> Task<Message> {
        match target {
            Target::File(path) => {
                let Screen::ExternalConfig(state) = &mut self.screen else {
                    return Task::none();
                };
                state.path = path.clone();
                state.opened = path.clone();
                state.file = None;
                state.error = None;
                state.busy = true;
                Task::perform(external_config::open(path.into()), |r| {
                    Message::ExternalConfig(Editor::Loaded(r))
                })
            }
            Target::CloseFile => {
                if let Screen::ExternalConfig(state) = &mut self.screen {
                    state.path.clear();
                    state.opened.clear();
                    state.file = None;
                    state.error = None;
                }
                Task::none()
            }
            Target::Close => {
                self.screen = Screen::Overview;
                Task::none()
            }
            Target::Window(id) => {
                self.screen = Screen::Overview;
                self.pending_close = Some(id);
                self.finish_pending_close()
            }
        }
    }

    pub(super) fn update_external_config(&mut self, action: Editor) -> Task<Message> {
        let Screen::ExternalConfig(state) = &mut self.screen else {
            return Task::none();
        };
        match action {
            Editor::HistoryLoaded(result) => {
                state.busy = false;
                match result {
                    Ok(paths) => state.recent = paths,
                    Err(()) => state.error = Some("external-history-error"),
                }
            }
            Editor::Loaded(result) => {
                state.busy = false;
                match result {
                    Ok(file) => state.file = Some(file),
                    Err(key) => state.error = Some(key),
                }
            }
            Editor::Picked(result) => {
                state.busy = false;
                if state.deferred_close.is_none() {
                    match result {
                        Ok(Some(path)) => return self.request_external_target(Target::File(path)),
                        Ok(None) => {}
                        Err(key) => state.error = Some(key),
                    }
                }
            }
            Editor::Saved(result) => {
                state.busy = false;
                match result {
                    Ok(remembered) => {
                        if let Some(id) = state.deferred_close.take() {
                            return self.external_target(Target::Window(id));
                        }
                        if remembered {
                            return self.external_target(Target::Close);
                        }
                        state.file = None;
                        state.error = Some("external-saved-history-error");
                    }
                    Err(key) => state.error = Some(key),
                }
            }
            _ if state.busy => return Task::none(),
            Editor::Keep => {
                if matches!(state.confirm, Some(Target::File(_))) {
                    state.path.clone_from(&state.opened);
                }
                state.confirm = None;
            }
            Editor::Discard => {
                if let Some(target) = state.confirm.take() {
                    return self.external_target(target);
                }
            }
            _ if state.confirm.is_some() => return Task::none(),
            Editor::Cancel => return self.request_external_target(Target::Close),
            Editor::CloseFile => return self.request_external_target(Target::CloseFile),
            Editor::Open(path) if !path.is_empty() => {
                if !std::path::Path::new(&path).is_absolute() {
                    state.error = Some("external-absolute-path");
                } else {
                    return self.request_external_target(Target::File(path));
                }
            }
            Editor::Path(path) => {
                state.path = path;
                state.history_open = false;
            }
            Editor::History(open) => state.history_open = open && !state.recent.is_empty(),
            Editor::Forget(path) => {
                state.history_open = false;
                state.busy = true;
                return history_task(move || history::update(&path, false));
            }
            Editor::Browse => {
                state.history_open = false;
                state.busy = true;
                return Task::perform(
                    picker::choose(self.i18n.text("external-browse"), state.path.clone()),
                    |r| Message::ExternalConfig(Editor::Picked(r)),
                );
            }
            Editor::Save if state.can_save() => {
                let file = state.file.as_ref().unwrap();
                let request = Replacement {
                    original: (*file.original).clone(),
                    contents: file.document.as_ref().unwrap().render(),
                };
                let path = state.opened.clone();
                state.error = None;
                state.busy = true;
                return Task::perform(
                    async move {
                        external_config::save(path.clone(), request).await?;
                        Ok(
                            tokio::task::spawn_blocking(move || history::update(&path, true))
                                .await
                                .is_ok_and(|r| r.is_ok()),
                        )
                    },
                    |r| Message::ExternalConfig(Editor::Saved(r)),
                );
            }
            Editor::Edit(i, field, value) => {
                if let Some(doc) = state.document_mut() {
                    doc.edit(i, field, value);
                }
            }
            Editor::Remove(i) => {
                if let Some(doc) = state.document_mut() {
                    doc.remove(i);
                }
            }
            _ => {}
        }
        if let Some(id) = state.deferred_close.take() {
            return self.request_external_target(Target::Window(id));
        }
        Task::none()
    }
}

fn history_task(
    f: impl FnOnce() -> std::io::Result<Vec<String>> + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async {
            tokio::task::spawn_blocking(f)
                .await
                .ok()
                .and_then(Result::ok)
                .ok_or(())
        },
        |result| Message::ExternalConfig(Editor::HistoryLoaded(result)),
    )
}
