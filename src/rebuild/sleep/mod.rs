use std::time::Duration;

use zbus::{Connection, Proxy, zvariant::OwnedFd};

use crate::command_runner::CommandRunner;

mod plasma;

/// Keep the returned logind descriptor open for the duration of the build.
pub(super) async fn inhibit(runner: &CommandRunner) -> Option<OwnedFd> {
    let request = async {
        let bus = Connection::system().await?;
        request(&bus, plasma::auto_sleep_enabled(runner, &bus)).await
    };
    match tokio::time::timeout(Duration::from_secs(3), request).await {
        Ok(Ok(lock)) => lock,
        Ok(Err(error)) => {
            eprintln!("nixos-manager: could not inhibit sleep: {error}");
            None
        }
        Err(_) => {
            eprintln!("nixos-manager: timed out requesting a sleep inhibitor");
            None
        }
    }
}

async fn request(
    bus: &Connection,
    desktop_auto_sleep: impl Future<Output = Option<bool>>,
) -> zbus::Result<Option<OwnedFd>> {
    let manager = Proxy::new(
        bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await?;
    let idle_action = manager.get_property::<String>("IdleAction").await;
    // logind reports IdleActionSec=infinity as USEC_INFINITY (u64::MAX).
    let logind_auto_sleep = matches!(
        idle_action.as_deref(),
        Ok("sleep" | "suspend" | "hibernate" | "hybrid-sleep" | "suspend-then-hibernate")
    ) && manager
        .get_property::<u64>("IdleActionUSec")
        .await
        .is_ok_and(|timeout| timeout > 0 && timeout != u64::MAX);
    if !logind_auto_sleep && desktop_auto_sleep.await != Some(true) {
        return Ok(None);
    }
    let lock = manager
        .call(
            "Inhibit",
            &(
                "sleep",
                "NixOS Manager",
                "Building the NixOS configuration",
                "block",
            ),
        )
        .await?;
    Ok(Some(lock))
}

#[cfg(test)]
mod tests {
    use std::{io::Read, os::unix::net::UnixStream};

    use super::*;
    use zbus::{
        Guid,
        connection::{Builder, socket::Channel},
    };

    struct LoginManager {
        idle_action: &'static str,
        idle_timeout: u64,
        writer: Option<UnixStream>,
    }

    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl LoginManager {
        #[zbus(property)]
        fn idle_action(&self) -> &str {
            self.idle_action
        }

        #[zbus(property, name = "IdleActionUSec")]
        fn idle_action_usec(&self) -> u64 {
            self.idle_timeout
        }

        fn inhibit(&mut self, what: &str, _who: &str, _why: &str, mode: &str) -> OwnedFd {
            assert_eq!((what, mode), ("sleep", "block"));
            std::os::fd::OwnedFd::from(self.writer.take().unwrap()).into()
        }
    }

    #[tokio::test]
    async fn holds_a_sleep_inhibitor_only_when_automatic_sleep_is_configured() {
        for (idle_action, idle_timeout, desktop_auto_sleep, inhibited) in [
            ("ignore", 1, None, false),
            ("lock", 1, Some(false), false),
            ("poweroff", 1, Some(false), false),
            ("suspend", 0, Some(false), false),
            ("suspend", u64::MAX, Some(false), false),
            ("suspend", 1, Some(false), true),
            ("hibernate", 1, Some(false), true),
            ("ignore", 1, Some(true), true),
        ] {
            let (mut reader, writer) = UnixStream::pair().unwrap();
            let (client, server) = Channel::pair();
            let guid = Guid::generate();
            let _server = Builder::authenticated_socket(server, guid.clone())
                .unwrap()
                .p2p()
                .name("org.freedesktop.login1")
                .unwrap()
                .serve_at(
                    "/org/freedesktop/login1",
                    LoginManager {
                        idle_action,
                        idle_timeout,
                        writer: Some(writer),
                    },
                )
                .unwrap()
                .build()
                .await
                .unwrap();
            let client = Builder::authenticated_socket(client, guid)
                .unwrap()
                .p2p()
                .build()
                .await
                .unwrap();
            let lock = request(&client, std::future::ready(desktop_auto_sleep))
                .await
                .unwrap();
            assert_eq!(lock.is_some(), inhibited);
            if lock.is_some() {
                reader.set_nonblocking(true).unwrap();
                let mut byte = [0];
                assert_eq!(
                    reader.read(&mut byte).unwrap_err().kind(),
                    std::io::ErrorKind::WouldBlock
                );
                drop(lock);
                assert_eq!(reader.read(&mut byte).unwrap(), 0);
            }
        }
    }
}
