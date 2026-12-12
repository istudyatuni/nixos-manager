use std::{collections::HashMap, ffi::CString, os::unix::ffi::OsStrExt, path::Path};

use iced::futures::StreamExt;
use url::Url;
use zbus::{
    Connection, Proxy,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

pub async fn choose(title: String, entered_path: String) -> Result<Option<String>, &'static str> {
    let folder = initial_folder(Path::new(&entered_path)).await;
    let uris = request(title, folder)
        .await
        .map_err(|_| "external-picker-error")?;
    let Some(uri) = uris else {
        return Ok(None);
    };
    let path = Url::parse(&uri)
        .ok()
        .and_then(|u| u.to_file_path().ok())
        .and_then(|p| p.into_os_string().into_string().ok())
        .ok_or("external-picker-error")?;
    Ok(Some(path))
}

async fn initial_folder(path: &Path) -> Option<Vec<u8>> {
    if !path.is_absolute() {
        return None;
    }
    for candidate in path.ancestors() {
        if tokio::fs::metadata(candidate)
            .await
            .is_ok_and(|meta| meta.is_dir())
        {
            return CString::new(candidate.as_os_str().as_bytes())
                .ok()
                .map(CString::into_bytes_with_nul);
        }
    }
    None
}

async fn request(title: String, folder: Option<Vec<u8>>) -> zbus::Result<Option<String>> {
    let bus = Connection::session().await?;
    let service = "org.freedesktop.portal.Desktop";
    let chooser = Proxy::new(
        &bus,
        service,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.FileChooser",
    )
    .await?;
    // Each invocation has its own bus connection and request object.
    let sender = bus
        .unique_name()
        .ok_or_else(|| zbus::Error::Failure("Missing bus name".into()))?;
    let sender = sender.as_str().trim_start_matches(':').replace('.', "_");
    let token = "nixos_manager";
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let request = Proxy::new(
        &bus,
        service,
        path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .await?;
    let mut responses = request.receive_signal("Response").await?;
    let mut options = HashMap::from([("handle_token", Value::from(token))]);
    if let Some(folder) = folder {
        options.insert("current_folder", Value::from(folder));
    }
    let handle: OwnedObjectPath = chooser
        .call("OpenFile", &("", title.as_str(), options))
        .await?;
    if handle.as_str() != path {
        return Err(zbus::Error::Failure("Unexpected request handle".into()));
    }
    let response = responses
        .next()
        .await
        .ok_or_else(|| zbus::Error::Failure("File chooser closed".into()))?;
    let (code, mut result): (u32, HashMap<String, OwnedValue>) = response.body().deserialize()?;
    match code {
        0 => result
            .remove("uris")
            .and_then(|v| Vec::<String>::try_from(v).ok())
            .and_then(|uris| uris.into_iter().next())
            .map(Some)
            .ok_or_else(|| zbus::Error::Failure("Missing file URI".into())),
        1 => Ok(None),
        _ => Err(zbus::Error::Failure("File chooser failed".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn suggests_the_closest_existing_folder_as_a_portal_byte_string() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.env");
        std::fs::write(&file, "").unwrap();
        let expected = CString::new(dir.path().as_os_str().as_bytes()).unwrap();
        for path in [dir.path(), &file, &dir.path().join("missing/config.env")] {
            assert_eq!(
                initial_folder(path).await.as_deref(),
                Some(expected.as_bytes_with_nul())
            );
        }
        assert_eq!(initial_folder(Path::new("")).await, None);
        assert_eq!(initial_folder(Path::new("relative/path")).await, None);
    }
}
