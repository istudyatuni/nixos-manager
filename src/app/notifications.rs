use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use iced::Task;
use zbus::{Connection, Proxy, zvariant::Value};

use crate::{config::NotificationThreshold, store_clean};

use super::{App, Message};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TimedOperation {
    Rebuild,
    Download,
    Store(store_clean::Operation),
}

pub(super) enum Level {
    Info,
    Error,
}

impl App {
    pub(super) fn start_operation_timer(&mut self, operation: TimedOperation) {
        self.operation_timer = Some((operation, Instant::now()));
    }

    pub(super) fn notify_completion(
        &mut self,
        operation: TimedOperation,
        content: impl FnOnce(&Self) -> Option<(Level, String)>,
    ) -> Task<Message> {
        let Some((_, started)) = self
            .operation_timer
            .take_if(|(active, _)| *active == operation)
        else {
            return Task::none();
        };
        let threshold = self
            .config
            .as_ref()
            .map_or_else(NotificationThreshold::default, |config| {
                config.notification_threshold
            });
        if self.pending_close.is_some() || !threshold.exceeded_by(started.elapsed()) {
            return Task::none();
        }
        let Some((level, body)) = content(self) else {
            return Task::none();
        };
        let name = self.title();
        Task::future(async move {
            match tokio::time::timeout(Duration::from_secs(3), notify(&name, &body, level)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("nixos-manager: could not send notification: {error}"),
                Err(_) => eprintln!("nixos-manager: timed out sending notification"),
            }
        })
        .discard()
    }
}

async fn notify(name: &str, body: &str, level: Level) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    send(&connection, name, body, level).await
}

async fn send(connection: &Connection, name: &str, body: &str, level: Level) -> zbus::Result<()> {
    let proxy = Proxy::new(
        connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;
    let icon = match level {
        Level::Info => "dialog-information",
        Level::Error => "dialog-error",
    };
    let hints = HashMap::from([
        ("desktop-entry", Value::from(env!("CARGO_PKG_NAME"))),
        ("urgency", Value::from(1u8)),
    ]);
    let _: u32 = proxy
        .call(
            "Notify",
            &(
                name,
                0u32,
                icon,
                name,
                body,
                Vec::<&str>::new(),
                hints,
                -1i32,
            ),
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use iced::futures::StreamExt;
    use zbus::{
        Guid, MessageStream,
        connection::{Builder, socket::Channel},
        zvariant::OwnedValue,
    };

    use super::*;

    #[tokio::test]
    async fn uses_normal_urgency_and_the_result_icon_for_desktop_notifications() -> zbus::Result<()>
    {
        let (client, server) = Channel::pair();
        let guid = Guid::generate();
        let server = Builder::authenticated_socket(server, guid.clone())?
            .p2p()
            .build()
            .await?;
        let client = Builder::authenticated_socket(client, guid)?
            .p2p()
            .build()
            .await?;
        let mut messages = MessageStream::from(&server);
        for (level, icon) in [
            (Level::Info, "dialog-information"),
            (Level::Error, "dialog-error"),
        ] {
            let call = send(&client, "Test app", "Operation result", level);
            let receive = async {
                let message = messages.next().await.expect("Notify method received")?;
                assert_eq!(message.header().member().unwrap().as_str(), "Notify");
                type Notify<'a> = (
                    &'a str,
                    u32,
                    &'a str,
                    &'a str,
                    &'a str,
                    Vec<&'a str>,
                    HashMap<&'a str, OwnedValue>,
                    i32,
                );
                let payload = message.body();
                let (app, replaces, app_icon, title, body, actions, hints, timeout) =
                    payload.deserialize::<Notify<'_>>()?;
                assert_eq!(
                    (app, title, body),
                    ("Test app", "Test app", "Operation result")
                );
                assert_eq!(app_icon, icon);
                assert_eq!(u8::try_from(&hints["urgency"])?, 1);
                assert_eq!(<&str>::try_from(&hints["desktop-entry"])?, "nixos-manager");
                assert!(actions.is_empty());
                assert_eq!((replaces, timeout), (0, -1));
                server.reply(&message.header(), &1u32).await
            };
            let (sent, received) = tokio::time::timeout(Duration::from_secs(3), async {
                tokio::join!(call, receive)
            })
            .await
            .expect("notification call completed");
            sent?;
            received?;
        }
        Ok(())
    }
}
