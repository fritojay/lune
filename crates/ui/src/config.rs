//! The app's settings for this run, from the command line and the
//! environment, decided once at startup so the rest of the app doesn't read
//! either.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use anyhow::bail;
use clap::Parser;

pub struct Config {
    pub db_path: PathBuf,
    pub config_path: PathBuf,
    pub window_state_path: PathBuf,
    pub thumbnail_dir: PathBuf,
    pub bench: bool,
    pub started: Instant,
    /// Where the app running on this library listens for later launches.
    pub instance_address: String,
    /// The launcher's activation token, which a later launch passes on so
    /// the running app may take focus on Wayland.
    pub activation_token: String,
    /// In a Flatpak, the native folder picker is the portal's, which hands
    /// back document-portal paths (`/run/user/<uid>/doc/...`) for folders the
    /// sandbox can only read. Those deliver no inotify events, so watching
    /// would silently stop: Qt's own dialog, which browses the sandbox and
    /// returns real paths, is used instead.
    pub in_flatpak: bool,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

/// QML-created objects have no constructor arguments, so they read the
/// command-line settings from here.
pub fn config() -> &'static Config {
    CONFIG.get_or_init(|| Config {
        db_path: PathBuf::new(),
        config_path: PathBuf::new(),
        window_state_path: PathBuf::new(),
        thumbnail_dir: PathBuf::new(),
        bench: false,
        started: Instant::now(),
        instance_address: String::new(),
        activation_token: String::new(),
        in_flatpak: false,
    })
}

/// Lune, a music player.
#[derive(Parser, Debug, PartialEq, Eq)]
#[command(name = "lune", version)]
struct Args {
    /// Library database (defaults to the platform data directory)
    #[arg(long = "db", value_name = "PATH")]
    db_path: Option<PathBuf>,
    /// Settings file (defaults to the platform config directory)
    #[arg(long = "config", value_name = "PATH")]
    config_path: Option<PathBuf>,
    /// Scroll the track list automatically, print timings and memory, and quit
    #[arg(long)]
    bench: bool,
}

struct Env {
    runtime_dir: Option<PathBuf>,
    flatpak_id: Option<String>,
    activation_token: String,
    in_flatpak: bool,
}

impl Env {
    fn read() -> Self {
        Self {
            runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            flatpak_id: std::env::var("FLATPAK_ID").ok(),
            activation_token: std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default(),
            in_flatpak: Path::new("/.flatpak-info").exists(),
        }
    }
}

fn config_from(args: Args, env: Env, started: Instant) -> anyhow::Result<Config> {
    let Args {
        db_path,
        config_path,
        bench,
    } = args;
    let db_path = match db_path {
        Some(path) => path,
        None => lune_core::default_db_path()?,
    };
    let config_path = match config_path {
        Some(path) => path,
        None => lune_core::default_config_path()?,
    };
    Ok(Config {
        window_state_path: lune_core::window_state_path(&db_path),
        thumbnail_dir: lune_core::thumbnail_dir(&db_path),
        instance_address: instance_address(&db_path, &env),
        db_path,
        config_path,
        bench,
        started,
        activation_token: env.activation_token,
        in_flatpak: env.in_flatpak,
    })
}

/// The local socket the app on `db_path` listens on. On Linux it's in the
/// per-user runtime folder rather than Qt's default, the shared `/tmp`;
/// instances of one Flatpak each get their own `/tmp` and share only the
/// app's folder in the runtime folder. Elsewhere Qt's default place for the
/// bare name is already per user.
fn instance_address(db_path: &Path, env: &Env) -> String {
    let name = lune_core::instance_name(db_path);
    let runtime_dir = env.runtime_dir.as_ref().filter(|dir| dir.is_absolute());
    let path = match (cfg!(target_os = "linux"), runtime_dir) {
        (true, Some(dir)) => match env.flatpak_id.as_deref() {
            Some(id) if !id.is_empty() => dir.join("app").join(id).join(&name),
            _ => dir.join(&name),
        },
        _ => return name,
    };
    path.to_str().map_or(name, str::to_owned)
}

pub fn from_command_line(started: Instant) -> anyhow::Result<Config> {
    let args = match Args::try_parse() {
        Ok(args) => args,
        // Without a console, clap's message (even for `--help`) would go nowhere.
        Err(err) if !crate::logging::HAS_CONSOLE => bail!("{err}"),
        Err(err) => err.exit(),
    };
    config_from(args, Env::read(), started)
}

/// Makes `config` the one [`config()`] returns. Must come before anything reads it.
pub fn set(config: Config) -> anyhow::Result<()> {
    if CONFIG.set(config).is_err() {
        bail!("configuration was read before it was set");
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/config_test.rs"]
mod tests;
