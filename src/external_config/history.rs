use std::{
    fs::{self, File},
    io,
    path::Path,
};

use crate::config::{prepare_json, read_json, state_directory};

const NAME: &str = "external-configs.json";

pub fn list() -> io::Result<Vec<String>> {
    Ok(read_json(&state_directory()?.join(NAME))?.unwrap_or_default())
}

pub fn update(path: &str, remember: bool) -> io::Result<Vec<String>> {
    update_in(&state_directory()?, path, remember)
}

fn update_in(directory: &Path, path: &str, remember: bool) -> io::Result<Vec<String>> {
    fs::create_dir_all(directory)?;
    let lock = File::open(directory)?;
    lock.lock()?;
    let file = directory.join(NAME);
    let mut paths: Vec<String> = read_json(&file)?.unwrap_or_default();
    paths.retain(|p| p != path);
    if remember {
        paths.insert(0, path.to_owned());
    }
    prepare_json(directory, &paths)?.persist(file)?;
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_concurrent_saves_and_only_forgets_the_selected_path() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        std::thread::scope(|s| {
            for path in ["/one", "/two"] {
                s.spawn(move || update_in(dir, path, true).unwrap());
            }
        });
        assert_eq!(update_in(dir, "/one", true).unwrap(), ["/one", "/two"]);
        assert_eq!(update_in(dir, "/one", false).unwrap(), ["/two"]);
        assert_eq!(
            read_json::<Vec<String>>(&dir.join(NAME)).unwrap().unwrap(),
            ["/two"]
        );
    }
}
