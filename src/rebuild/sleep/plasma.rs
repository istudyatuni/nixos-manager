use tokio::process::Command;
use zbus::{Connection, Proxy};

use crate::command_runner::CommandRunner;

const POWERDEVIL: &str = "org.kde.Solid.PowerManagement";

pub(super) async fn auto_sleep_enabled(
    runner: &CommandRunner,
    system_bus: &Connection,
) -> Option<bool> {
    let session_bus = Connection::session().await.ok()?;
    let power = Proxy::new(
        &session_bus,
        POWERDEVIL,
        "/org/kde/Solid/PowerManagement",
        POWERDEVIL,
    )
    .await
    .ok()?;
    let profile: String = power.call("currentProfile", &()).await.ok()?;
    if !matches!(profile.as_str(), "AC" | "Battery" | "LowBattery") {
        return None;
    }

    let action = setting(runner, &profile, "AutoSuspendAction").await?;
    let timeout = setting(runner, &profile, "AutoSuspendIdleTimeoutSec").await?;
    match configured_auto_sleep(&action, &timeout) {
        Some(enabled) => Some(enabled),
        None => default_auto_sleep(system_bus, &session_bus).await,
    }
}

fn configured_auto_sleep(action: &str, timeout: &str) -> Option<bool> {
    // PowerDevil supplies a positive timeout for every profile when the key is absent.
    if !timeout.is_empty() && !timeout.parse::<i32>().is_ok_and(|seconds| seconds > 0) {
        return Some(false);
    }
    // PowerDevil's PowerButtonAction values for sleep and hibernation.
    match action {
        "" => None,
        "1" | "2" => Some(true),
        _ => Some(false),
    }
}

async fn default_auto_sleep(system_bus: &Connection, session_bus: &Connection) -> Option<bool> {
    let system = Proxy::new(
        system_bus,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
    .ok()?;
    if !system
        .get_property::<String>("Virtualization")
        .await
        .ok()?
        .is_empty()
    {
        return Some(false);
    }
    // PowerDevil defaults to automatic suspend on physical systems that support it.
    let power = Proxy::new(
        session_bus,
        "org.freedesktop.PowerManagement",
        "/org/freedesktop/PowerManagement",
        "org.freedesktop.PowerManagement",
    )
    .await
    .ok()?;
    power.call("CanSuspend", &()).await.ok()
}

async fn setting(runner: &CommandRunner, profile: &str, key: &str) -> Option<String> {
    let mut command = Command::new("kreadconfig6");
    command.args([
        "--file",
        "powerdevilrc",
        "--group",
        profile,
        "--group",
        "SuspendAndShutdown",
        "--key",
        key,
    ]);
    let output = runner.output(&mut command).await.ok()?;
    output.status.success().then_some(())?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::configured_auto_sleep;

    #[test]
    fn only_sleep_actions_with_an_enabled_timer_inhibit_sleep() {
        assert_eq!(configured_auto_sleep("0", "600"), Some(false));
        assert_eq!(configured_auto_sleep("8", "600"), Some(false));
        assert_eq!(configured_auto_sleep("1", "0"), Some(false));
        assert_eq!(configured_auto_sleep("", "0"), Some(false));
        assert_eq!(configured_auto_sleep("1", "600"), Some(true));
        assert_eq!(configured_auto_sleep("2", ""), Some(true));
        assert_eq!(configured_auto_sleep("", ""), None);
    }
}
