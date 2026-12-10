use std::{
    borrow::Cow,
    env, fs,
    io::{self, Write},
    num::{NonZeroU32, NonZeroUsize},
    os::unix::fs::PermissionsExt,
    path::{self, Component, Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use tempfile::NamedTempFile;
use url::{ParseError, Url};

use crate::i18n::LanguagePreference;

pub const CONFIG_DIRECTORY: &str = ".config/nixos-manager";
pub const DEFAULT_REPO_PATH: &str = "~/.config/nixos-manager/repo";
pub const DEFAULT_UI_SCALE: u16 = 100;
pub const MIN_LOG_LINE_LIMIT: NonZeroUsize = NonZeroUsize::new(100).unwrap();
pub const DEFAULT_LOG_LINE_LIMIT: NonZeroUsize = NonZeroUsize::new(10_000).unwrap();
pub const UI_SCALES: [u16; 6] = [75, 90, DEFAULT_UI_SCALE, 110, 125, 150];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogRetention {
    Disabled,
    Day,
    Week,
    #[default]
    Month,
    Year,
    Forever,
    Custom(NonZeroU32),
}

impl LogRetention {
    pub fn days(self) -> Option<u32> {
        Some(match self {
            Self::Disabled => 0,
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Year => 365,
            Self::Forever => return None,
            Self::Custom(days) => days.get(),
        })
    }
}

pub const fn default_empty_log_retention() -> LogRetention {
    LogRetention::Day
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationThreshold {
    Never,
    #[default]
    TenMinutes,
    TwentyMinutes,
    ThirtyMinutes,
    Hour,
    Custom(NonZeroU32),
}

impl NotificationThreshold {
    pub fn minutes(self) -> Option<NonZeroU32> {
        NonZeroU32::new(match self {
            Self::Never => 0,
            Self::TenMinutes => 10,
            Self::TwentyMinutes => 20,
            Self::ThirtyMinutes => 30,
            Self::Hour => 60,
            Self::Custom(minutes) => minutes.get(),
        })
    }

    pub fn exceeded_by(self, elapsed: Duration) -> bool {
        self.minutes()
            .is_some_and(|minutes| elapsed > Duration::from_secs(u64::from(minutes.get()) * 60))
    }
}

#[derive(Clone, Deserialize, PartialEq, Eq, Serialize)]
pub struct Config {
    #[serde(default)]
    pub language: LanguagePreference,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: u16,
    #[serde(default = "default_log_line_limit")]
    pub log_line_limit: NonZeroUsize,
    #[serde(default)]
    pub log_retention: LogRetention,
    #[serde(default = "default_empty_log_retention")]
    pub empty_log_retention: LogRetention,
    #[serde(default)]
    pub notification_threshold: NotificationThreshold,
    pub repository: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
    pub path: PathBuf,
    pub branch: String,
    #[serde(default)]
    pub flake_directory: PathBuf,
    #[serde(flatten)]
    pub(crate) extra: Map<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: LanguagePreference::default(),
            ui_scale: DEFAULT_UI_SCALE,
            log_line_limit: DEFAULT_LOG_LINE_LIMIT,
            log_retention: LogRetention::default(),
            empty_log_retention: default_empty_log_retention(),
            notification_threshold: NotificationThreshold::default(),
            repository: String::new(),
            token: String::new(),
            path: DEFAULT_REPO_PATH.into(),
            branch: String::new(),
            flake_directory: PathBuf::new(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum SaveError {
    Repository(RepositoryUrlError),
    Token,
    Path,
    Branch,
    FlakeDirectory,
    Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryUrlError {
    InvalidUrl,
    RequiresHttps,
    InvalidDomain,
    InvalidPath,
}

#[derive(Debug, Clone)]
pub struct LoadError;

pub fn state_directory() -> io::Result<PathBuf> {
    let path = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".local/state")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no state directory"))?;
    Ok(path.join(env!("CARGO_PKG_NAME")))
}

pub fn load() -> Result<Option<Config>, LoadError> {
    let home = env::home_dir().ok_or(LoadError)?;
    let file = home.join(CONFIG_DIRECTORY).join("config.json");
    let Some(mut config) = read_json::<Config>(&file).map_err(|_| LoadError)? else {
        return Ok(None);
    };
    config.validate(&home, false).map_err(|_| LoadError)?;
    Ok(Some(config))
}

pub fn save(mut config: Config, repository_required: bool) -> Result<Config, SaveError> {
    let home = env::home_dir().ok_or(SaveError::Write)?;
    config.validate(&home, repository_required)?;

    let directory = home.join(CONFIG_DIRECTORY);
    prepare_json(&directory, &config)
        .map_err(|_| SaveError::Write)?
        .persist(directory.join("config.json"))
        .map_err(|_| SaveError::Write)?;
    Ok(config)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn prepare_json(directory: &Path, value: &impl Serialize) -> io::Result<NamedTempFile> {
    fs::create_dir_all(directory)?;
    // NamedTempFile creates files with mode 0600 on Unix.
    let mut file = NamedTempFile::new_in(directory)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    Ok(file)
}

impl Config {
    pub fn repository_path(&self) -> Option<&Path> {
        (!self.repository.is_empty()).then_some(self.path.as_path())
    }

    pub fn requires_repository(&self) -> bool {
        !self.repository.is_empty() || !self.token.is_empty() || !self.branch.is_empty()
    }

    fn validate(&mut self, home: &Path, repository_required: bool) -> Result<(), SaveError> {
        self.flake_directory = relative_flake_directory(&self.flake_directory)?;
        if !UI_SCALES.contains(&self.ui_scale) {
            self.ui_scale = DEFAULT_UI_SCALE;
        }
        self.log_line_limit = self.log_line_limit.max(MIN_LOG_LINE_LIMIT);

        // Interface preferences can be saved before a repository is set up.
        if !repository_required && !self.requires_repository() {
            self.path = absolute_repo_path(&self.path, home)?;
            return Ok(());
        }

        self.repository =
            github_repository(self.repository.trim()).map_err(SaveError::Repository)?;

        let token = self.token.trim();
        if !valid_token(token) {
            return Err(SaveError::Token);
        }
        self.token = token.to_owned();

        self.path = absolute_repo_path(&self.path, home)?;

        let branch = self.branch.trim();
        if !valid_branch(branch) {
            return Err(SaveError::Branch);
        }
        self.branch = branch.to_owned();
        Ok(())
    }
}

const fn default_ui_scale() -> u16 {
    DEFAULT_UI_SCALE
}

const fn default_log_line_limit() -> NonZeroUsize {
    DEFAULT_LOG_LINE_LIMIT
}

fn relative_flake_directory(input: &Path) -> Result<PathBuf, SaveError> {
    if input.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(SaveError::FlakeDirectory);
    }

    let mut directory = PathBuf::new();
    for component in input.components() {
        match component {
            Component::Normal(name) => directory.push(name),
            Component::CurDir => {}
            _ => return Err(SaveError::FlakeDirectory),
        }
    }
    Ok(directory)
}

pub fn display_repo_path<'a>(path: &'a Path, home: Option<&Path>) -> Cow<'a, Path> {
    let Some(relative) = home.and_then(|home| path.strip_prefix(home).ok()) else {
        return Cow::Borrowed(path);
    };

    let tilde = Path::new("~");
    if relative.as_os_str().is_empty() {
        Cow::Borrowed(tilde)
    } else {
        Cow::Owned(tilde.join(relative))
    }
}

pub fn github_repository(input: &str) -> Result<String, RepositoryUrlError> {
    let url = github_url(input)?;
    let mut segments = url.path_segments().ok_or(RepositoryUrlError::InvalidPath)?;
    let (Some(owner), Some(repo)) = (segments.next(), segments.next()) else {
        return Err(RepositoryUrlError::InvalidPath);
    };
    let name = repo.strip_suffix(".git").unwrap_or(repo);
    let valid_owner = !owner.is_empty()
        && owner
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && !owner.starts_with('-')
        && !owner.ends_with('-');
    let valid_repo = !matches!(name, "" | "." | "..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));

    (valid_owner && valid_repo)
        .then(|| format!("https://github.com/{owner}/{repo}"))
        .ok_or(RepositoryUrlError::InvalidPath)
}

pub fn github_url(input: &str) -> Result<Url, RepositoryUrlError> {
    let url = Url::parse(input).map_err(|error| match error {
        ParseError::EmptyHost
        | ParseError::IdnaError
        | ParseError::InvalidDomainCharacter
        | ParseError::InvalidIpv4Address
        | ParseError::InvalidIpv6Address => RepositoryUrlError::InvalidDomain,
        _ => RepositoryUrlError::InvalidUrl,
    })?;
    if url.scheme() != "https" {
        return Err(RepositoryUrlError::RequiresHttps);
    }
    if url.host_str() != Some("github.com") {
        return Err(RepositoryUrlError::InvalidDomain);
    }
    if url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return Err(RepositoryUrlError::InvalidUrl);
    }

    Ok(url)
}

pub fn absolute_repo_path(input: &Path, home: &Path) -> Result<PathBuf, SaveError> {
    if input.as_os_str().is_empty() || input.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(SaveError::Path);
    }

    if let Ok(relative) = input.strip_prefix("~") {
        return Ok(home.join(relative));
    }

    path::absolute(input).map_err(|_| SaveError::Path)
}

pub fn valid_token(token: &str) -> bool {
    !token
        .chars()
        .any(|character| character.is_whitespace() || character == '\0')
}

pub fn valid_branch(branch: &str) -> bool {
    // These are the Git branch-name rules for literal names.
    branch != "HEAD"
        && !branch.starts_with('-')
        && !branch.ends_with('.')
        && !branch.contains("..")
        && !branch.contains("@{")
        && !branch
            .bytes()
            .any(|byte| byte <= b' ' || byte == 127 || b"~^:?*[\\".contains(&byte))
        && branch
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_preserves_unknown_fields_when_saving() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("config.json");
        let future_option = serde_json::json!({"values": ["new", 42, true, null]});
        let original = serde_json::json!({
            "repository": "",
            "path": "/test/repository",
            "branch": "",
            "ui_scale": 100,
            "future_option": future_option,
            "another_option": null,
        });
        fs::write(&file, original.to_string())?;

        let mut config = read_json::<Config>(&file)?.unwrap();
        config.ui_scale = 125;
        config.validate(Path::new("/test"), false).unwrap();
        prepare_json(directory.path(), &config)?.persist(&file)?;

        let saved = read_json::<Value>(&file)?.unwrap();
        assert_eq!(saved["ui_scale"], 125);
        assert_eq!(saved["future_option"], future_option);
        assert_eq!(saved.get("another_option"), Some(&Value::Null));
        Ok(())
    }

    #[test]
    fn notifications_use_the_configured_duration_threshold() {
        for (threshold, minutes) in [
            (NotificationThreshold::default(), 10),
            (NotificationThreshold::TwentyMinutes, 20),
            (NotificationThreshold::ThirtyMinutes, 30),
            (NotificationThreshold::Hour, 60),
            (
                NotificationThreshold::Custom(NonZeroU32::new(3).unwrap()),
                3,
            ),
        ] {
            let limit = Duration::from_secs(minutes * 60);
            assert!(!threshold.exceeded_by(limit));
            assert!(threshold.exceeded_by(limit + Duration::from_secs(1)));
        }
        assert!(!NotificationThreshold::Never.exceeded_by(Duration::MAX));
    }

    #[test]
    fn config_raises_an_old_log_limit_below_the_minimum() {
        let mut config = Config {
            log_line_limit: NonZeroUsize::new(99).unwrap(),
            ..Config::default()
        };
        config.validate(Path::new("/home/test"), false).unwrap();
        assert_eq!(config.log_line_limit.get(), 100);
    }
}
