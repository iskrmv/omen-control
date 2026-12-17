//! Updates from GitHub Releases. No server of our own is involved.
use omen_core::release::{find_update, Update};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(not(windows))]
#[path = "linux/update.rs"]
mod system;
#[cfg(windows)]
#[path = "windows/update.rs"]
mod system;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// "owner/name". GitHub Actions sets this to the repository that builds the
/// release, so a fork updates from itself.
pub const REPO: &str = match option_env!("GITHUB_REPOSITORY") {
    Some(r) => r,
    None => "iskrmv/omen-control",
};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Update),
    Downloading(u8),
    Installing,
    Failed(String),
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Updater {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { state: Arc::default(), wake: Arc::new(wake) }
    }
    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn set(&self, s: State) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
        (self.wake)();
    }

    /// Check shortly after start and then once a day, while `enabled`.
    pub fn check_daily(&self, enabled: impl Fn() -> bool + Send + 'static) {
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(20));
            loop {
                if enabled() && matches!(me.state(), State::Idle | State::Current | State::Failed(_)) {
                    // Being offline is normal, so a background check stays quiet.
                    me.set(match check() {
                        Ok(Some(u)) => State::Available(u),
                        Ok(None) => State::Current,
                        Err(_) => State::Idle,
                    });
                }
                std::thread::sleep(Duration::from_secs(24 * 3600));
            }
        });
    }

    pub fn check_now(&self) {
        self.set(State::Checking);
        let me = self.clone();
        std::thread::spawn(move || {
            me.set(match check() {
                Ok(Some(u)) => State::Available(u),
                Ok(None) => State::Current,
                Err(e) => State::Failed(format!("The update check failed: {e}.")),
            })
        });
    }

    pub fn install(&self, update: Update) {
        if !system::installs_itself() {
            // Belongs to the package manager.
            return system::open_download_page();
        }
        self.set(State::Downloading(0));
        let me = self.clone();
        std::thread::spawn(move || {
            let progress = |done: u64| me.set(State::Downloading((done * 100 / update.size).min(100) as u8));
            let result = download(&update, progress).and_then(|data| {
                me.set(State::Installing);
                // Does not return when it works: the new version takes over.
                Err(system::install(data))
            });
            if let Err::<(), _>(e) = result {
                me.set(State::Failed(format!("The update was not installed: {e}.")));
            }
        });
    }

    /// False when updating only means opening the download page.
    pub fn installs_itself(&self) -> bool {
        system::installs_itself()
    }
}

fn api_url() -> String {
    #[cfg(feature = "test-hooks")]
    if let Ok(base) = std::env::var("OMEN_TEST_SERVER") {
        return format!("{base}/latest");
    }
    format!("https://api.github.com/repos/{REPO}/releases/latest")
}

fn download_base() -> String {
    #[cfg(feature = "test-hooks")]
    if let Ok(base) = std::env::var("OMEN_TEST_SERVER") {
        return base;
    }
    format!("https://github.com/{REPO}/releases/download/")
}

fn check() -> Result<Option<Update>, String> {
    let json = system::get(&api_url(), 4 * 1024 * 1024, |_| {})?;
    find_update(&json, VERSION, &download_base(), system::wanted)
}

/// Fetch the file and make sure it is the one the release describes.
fn download(update: &Update, progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    let data = system::get(&update.url, update.size, progress)?;
    let hash: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if data.len() as u64 != update.size || hash != update.sha256 {
        return Err("the download does not match its checksum".into());
    }
    Ok(data)
}
