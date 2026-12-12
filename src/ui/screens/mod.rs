pub mod build_history;
pub mod cache_settings;
pub mod external_config;
pub mod overview;
pub mod settings;
pub mod store_clean;

pub enum Screen {
    Overview,
    ConfirmJournalDeletion {
        request: u64,
        actions: usize,
        errors: usize,
    },
    ExternalConfig(Box<external_config::State>),
    StoreMaintenance,
    BuildHistory(build_history::State),
    CacheSettings(Box<cache_settings::State>),
    Settings(Box<settings::State>),
}
