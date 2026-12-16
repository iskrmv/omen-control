//! Updates from GitHub Releases. No server of our own is involved.
use crate::platform;
use omen_core::release::{find_update, Update};
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// "owner/name". GitHub Actions sets this to the repository that builds the
/// release, so a fork updates from itself.
const REPO: &str = match option_env!("GITHUB_REPOSITORY") {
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
        self.set(State::Downloading(0));
        let me = self.clone();
        std::thread::spawn(move || {
            let progress = |done: u64| me.set(State::Downloading((done * 100 / update.size).min(100) as u8));
            match download(&update, progress) {
                // The installer asks this process to quit and starts the new one.
                Ok(mut installer) => {
                    me.set(State::Installing);
                    // Normally this process is gone before the wait returns.
                    let _ = installer.wait();
                    me.set(State::Failed("The installer stopped before it finished. Try again.".into()));
                }
                Err(e) => me.set(State::Failed(format!("The update was not installed: {e}."))),
            }
        });
    }
}

fn api_url() -> String {
    #[cfg(feature = "update-test")]
    if let Ok(base) = std::env::var("OMEN_TEST_SERVER") {
        return format!("{base}/latest");
    }
    format!("https://api.github.com/repos/{REPO}/releases/latest")
}

fn download_base() -> String {
    #[cfg(feature = "update-test")]
    if let Ok(base) = std::env::var("OMEN_TEST_SERVER") {
        return base;
    }
    format!("https://github.com/{REPO}/releases/download/")
}

fn check() -> Result<Option<Update>, String> {
    let json = get(&api_url(), 4 * 1024 * 1024, |_| {})?;
    find_update(&json, VERSION, &download_base())
}

fn download(update: &Update, progress: impl FnMut(u64)) -> Result<std::process::Child, String> {
    let data = get(&update.url, update.size, progress)?;
    let hash: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if data.len() as u64 != update.size || hash != update.sha256 {
        return Err("the download does not match its checksum".into());
    }
    // Program Files, not Temp: this file is about to run as administrator, so
    // nothing without those rights may be able to swap it.
    let dir = platform::install_dir().join("update");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("omen-control-setup.exe");
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    std::process::Command::new(path).args(["/S", "/UPDATE"]).spawn().map_err(|e| e.to_string())
}

/// Closes a WinHTTP handle when it goes out of scope.
struct Http(*mut c_void);
impl Http {
    fn new(h: *mut c_void) -> Result<Self, String> {
        if h.is_null() {
            Err(offline(windows::core::Error::from_thread()))
        } else {
            Ok(Self(h))
        }
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn offline(e: windows::core::Error) -> String {
    format!("GitHub could not be reached (error {})", e.code().0 & 0xFFFF)
}

/// GET with certificate checks and proxy settings handled by Windows.
fn get(url: &str, limit: u64, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    let secure = url.starts_with("https://");
    if !secure && !cfg!(feature = "update-test") {
        return Err("only secure links are allowed".into());
    }
    let rest = url.split_once("://").ok_or("bad link")?.1;
    let (host, path) = rest.split_once('/').ok_or("bad link")?;
    let (host, port) = match host.split_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| "bad link")?),
        None => (host, if secure { 443 } else { 80 }),
    };
    unsafe {
        let agent = HSTRING::from(format!("omen-control/{VERSION}"));
        let session =
            Http::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connection = Http::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let request = Http::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(format!("/{path}")),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) },
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(offline)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(offline)?;
        match status {
            200 => {}
            404 => return Err(format!("no release was found at github.com/{REPO}")),
            403 | 429 => return Err("GitHub is limiting requests, try again in an hour".into()),
            code => return Err(format!("GitHub answered with code {code}")),
        }
        let mut data = vec![];
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).map_err(offline)?;
            if read == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&chunk[..read as usize]);
            if data.len() as u64 > limit {
                return Err("the download is larger than announced".into());
            }
            progress(data.len() as u64);
        }
    }
}
