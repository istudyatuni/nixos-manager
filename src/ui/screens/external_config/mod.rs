use iced::window;

use crate::external_config::{Loaded, Saved, env::Field};

mod view;

#[derive(Clone)]
pub enum Target {
    File(String),
    CloseFile,
    Close,
    Window(window::Id),
}

#[derive(Clone)]
pub enum Message {
    SelectEnv,
    Path(String),
    Open(String),
    CloseFile,
    Browse,
    Picked(Result<Option<String>, &'static str>),
    History(bool),
    Forget(String),
    HistoryLoaded(Result<Vec<String>, ()>),
    Loaded(Result<Loaded, &'static str>),
    Edit(usize, Field, String),
    Remove(usize),
    Cancel,
    Keep,
    Discard,
    Save,
    Saved(Result<Saved, &'static str>),
}

#[derive(Default)]
pub struct State {
    pub path: String,
    pub opened: String,
    pub file: Option<Loaded>,
    pub recent: Vec<String>,
    pub history_open: bool,
    pub busy: bool,
    pub confirm: Option<Target>,
    pub deferred_close: Option<window::Id>,
    pub error: Option<&'static str>,
}

impl State {
    pub fn dirty(&self) -> bool {
        self.file.as_ref().is_some_and(|f| {
            f.document
                .as_ref()
                .is_ok_and(|doc| doc.render() != f.original.contents.as_deref().unwrap_or_default())
        })
    }

    pub fn editable(&self) -> bool {
        !self.busy
            && self.path == self.opened
            && self.confirm.is_none()
            && self.file.as_ref().is_some_and(|f| {
                f.document.is_ok()
                    && !f
                        .original
                        .target
                        .starts_with(nixos_manager_apply_protocol::STORE)
            })
    }

    pub fn document_mut(&mut self) -> Option<&mut crate::external_config::env::Document> {
        if !self.editable() {
            return None;
        }
        self.file.as_mut()?.document.as_mut().ok()
    }

    pub fn can_save(&self) -> bool {
        self.editable()
            && self.file.as_ref().is_some_and(|f| {
                (f.original.contents.is_none() || self.dirty())
                    && f.document.as_ref().is_ok_and(|doc| doc.errors().is_empty())
            })
    }
}
