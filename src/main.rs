mod app;
mod attic;
mod command_runner;
mod config;
mod git;
mod i18n;
mod rebuild;
mod session_log;
mod store_clean;
mod ui;

use app::App;
use iced::{Size, window};
use session_log::SessionLog;

fn main() -> iced::Result {
    let mut args = std::env::args_os().skip(1);
    if args
        .next()
        .is_some_and(|arg| arg == git::CREDENTIAL_HELPER_FLAG)
    {
        if args.next().is_some_and(|action| action == "get") && git::write_credential().is_err() {
            std::process::exit(1);
        }
        return Ok(());
    }

    let config = config::load();
    let retention = config
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map_or_else(config::LogRetention::default, |config| config.log_retention);
    let session_log = match SessionLog::start(retention) {
        Ok(log) => log,
        Err(error) => {
            eprintln!("nixos-manager: could not open session log: {error}");
            None
        }
    };
    let log_sender = session_log.as_ref().map(SessionLog::sender);
    let result = iced::application(
        move || App::boot(config.clone(), log_sender.clone()),
        App::update,
        App::view,
    )
    .title(App::title)
    .theme(App::theme)
    .font(ui::icon::FONT)
    .scale_factor(App::scale_factor)
    .subscription(App::subscription)
    .window(window::Settings {
        size: Size::new(800.0, 540.0),
        min_size: Some(Size::new(560.0, 420.0)),
        exit_on_close_request: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: env!("CARGO_PKG_NAME").into(),
            ..Default::default()
        },
        ..window::Settings::default()
    })
    .run();
    if let Some(log) = session_log {
        log.finish();
    }
    result
}
