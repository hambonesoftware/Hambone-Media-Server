//! Native Windows notification-area controller. No browser framework or console.
use crate::config::Settings;
use std::{
    cell::RefCell,
    ffi::{c_void, OsStr},
    fs::{self, File, OpenOptions},
    mem::{size_of, zeroed},
    net::{IpAddr, TcpListener},
    os::windows::{ffi::OsStrExt, io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS,
        HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
    },
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        LibraryLoader::GetModuleHandleW,
        Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_SZ,
        },
        Threading::{CreateMutexW, CREATE_NO_WINDOW},
    },
    UI::{
        Shell::{
            ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD,
            NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        },
        WindowsAndMessaging::*,
    },
};

const CALLBACK: u32 = WM_APP + 1;
const TIMER_ID: usize = 1;
const ICON_ID: u32 = 1;
const ID_OPEN: usize = 100;
const ID_START: usize = 101;
const ID_STOP: usize = 102;
const ID_STATUS: usize = 103;
const ID_EXIT: usize = 104;
const ID_SETTINGS: usize = 105;
const ID_MOBILE: usize = 106;
const ID_LIBRARY: usize = 107;
const ID_BACKUP: usize = 108;
const ID_RESTORE: usize = 109;
const ID_STARTUP: usize = 110;
const ID_LIBRARY_MOVIES: usize = 111;
const ID_LIBRARY_TV: usize = 112;
const ID_LIBRARY_MUSIC: usize = 113;
const ID_LIBRARY_PHOTOS: usize = 114;
const ID_LIBRARY_HOME: usize = 115;
const START_LIMIT: Duration = Duration::from_secs(25);
const STOP_LIMIT: Duration = Duration::from_secs(15);

const STOP_ENV: &str = "HAMBONE_TRAY_STOP_FILE";

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn io_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}
fn message(hwnd: HWND, text: &str, flags: u32) -> i32 {
    let caption = wide("Hambone Media Server");
    let text = wide(text);
    unsafe { MessageBoxW(hwnd, text.as_ptr(), caption.as_ptr(), flags) }
}
pub fn show_error(text: &str) {
    message(null_mut(), text, MB_OK | MB_ICONERROR);
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "HamboneMediaServer";
fn startup_enabled() -> Result<bool, String> {
    let mut size = 0u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(RUN_VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    match code {
        ERROR_SUCCESS => Ok(size > 0),
        ERROR_FILE_NOT_FOUND => Ok(false),
        _ => Err(format!(
            "Could not inspect startup setting: {}",
            std::io::Error::from_raw_os_error(code as i32)
        )),
    }
}
fn startup_set(exe: &std::path::Path, enabled: bool) -> Result<(), String> {
    let code = if enabled {
        if !exe.is_absolute() || !exe.is_file() {
            return Err("Missing absolute HMS executable.".into());
        }
        let path = exe.to_str().ok_or("Executable path is not Unicode")?;
        // Microsoft documents a 260-character Run value limit. The command
        // contains only the current absolute executable, quoted, no arguments.
        let command = format!("\"{path}\"");
        if command.encode_utf16().count() > 260 || path.contains(['\"', '\r', '\n']) {
            return Err(
                "Move HMS.exe to a shorter local path before enabling launch at sign-in.".into(),
            );
        }
        let value = wide(command);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN_KEY).as_ptr(),
                wide(RUN_VALUE).as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        }
    } else {
        unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN_KEY).as_ptr(),
                wide(RUN_VALUE).as_ptr(),
            )
        }
    };
    if code == ERROR_SUCCESS || (!enabled && code == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err(format!(
            "Could not change startup setting: {}",
            std::io::Error::from_raw_os_error(code as i32)
        ))
    }
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
fn single_instance() -> Result<Handle, String> {
    let name = wide("Local\\HamboneMediaServerTray");
    let mutex = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    if mutex.is_null() {
        return Err(io_error("Could not create companion mutex"));
    }
    let result = Handle(mutex);
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err("The Hambone tray is already running. Check the notification area (including hidden icons).".into());
    }
    Ok(result)
}

fn create_icon() -> (HICON, bool) {
    // 32-bit opaque BGRA bitmap, soft-white H and amber play triangle on dark
    // background. An ordinary application icon is the safe fallback.
    let mut bgra = [0u8; 32 * 32 * 4];
    for y in 0usize..32 {
        for x in 0usize..32 {
            let is_h = (x >= 5 && x <= 8 && y >= 7 && y <= 24)
                || (x >= 14 && x <= 17 && y >= 7 && y <= 24)
                || (x >= 8 && x <= 14 && y >= 14 && y <= 17);
            let is_play = (21..=28).contains(&x) && y.abs_diff(16) <= 28 - x;
            let (b, g, r) = if is_h {
                (231, 239, 244)
            } else if is_play {
                (101, 173, 233)
            } else {
                (9, 9, 10)
            };
            let i = (y * 32 + x) * 4;
            bgra[i..i + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    let mask = [0u8; 32 * 4];
    unsafe {
        let icon = CreateIcon(
            GetModuleHandleW(null()),
            32,
            32,
            1,
            32,
            mask.as_ptr(),
            bgra.as_ptr(),
        );
        if !icon.is_null() {
            (icon, true)
        } else {
            (LoadIconW(null_mut(), IDI_APPLICATION), false)
        }
    }
}

/// Closing a job kills this app's managed subprocess tree, including FFmpeg.
/// A normal user-triggered stop first signals the server and drains; job closure
/// is the cleanup fallback if the tray crashes or the server is unresponsive.
struct Managed {
    child: Child,
    _job: Handle,
    stop_marker: Option<PathBuf>,
}
impl Managed {
    fn launch(command: &mut Command, stop_marker: Option<PathBuf>) -> Result<Self, String> {
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io_error("Could not create process job"));
        }
        let job = Handle(job);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io_error("Could not configure process job"));
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("Could not start process: {e}"))?;
        if unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) } == 0 {
            let reason = io_error("Could not manage child process safely");
            let _ = child.kill();
            let _ = child.wait();
            return Err(reason);
        }
        Ok(Self {
            child,
            _job: job,
            stop_marker,
        })
    }
    fn signal_stop(&self) -> Result<(), String> {
        let Some(path) = &self.stop_marker else {
            return Err("No server stop marker".into());
        };
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(format!("Could not signal graceful stop: {e}")),
        }
    }
}
impl Drop for Managed {
    fn drop(&mut self) {
        if let Some(p) = &self.stop_marker {
            let _ = fs::remove_file(p);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Stopped,
    Setup,
    Starting,
    Running,
    Stopping,
    Failed,
}
struct NewLibrary {
    name: String,
    kind: &'static str,
    root: PathBuf,
}
struct Controller {
    server: PathBuf,
    port: u16,
    bind: IpAddr,
    root_ca: Option<PathBuf>,
    url: String,
    instance: String,
    data: PathBuf,
    settings: PathBuf,
    log: PathBuf,
    child: Option<Managed>,
    phase: Phase,
    status: String,
    deadline: Option<Instant>,
    last_health: Instant,
    exit_requested: bool,
    fail_after_stop: bool,
    forced_stop: bool,
    /// Open the dashboard once, when the first setup's server is ready.
    welcome: bool,
    /// Folder waiting for the server to stop before it can be added.
    new_library: Option<NewLibrary>,
    icon: HICON,
    own_icon: bool,
    taskbar_created: u32,
    added: bool,
}
impl Controller {
    fn new() -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;

        let data =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable.")?)
                .join("HamboneMediaServer");
        fs::create_dir_all(&data)
            .map_err(|e| format!("Could not create local data folder: {e}"))?;
        let (icon, own_icon) = create_icon();
        if icon.is_null() {
            return Err("Could not create tray icon.".into());
        }
        let taskbar_created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
        Ok(Self {
            server: exe,
            bind: crate::config::default_bind(),
            root_ca: None,
            url: "http://127.0.0.1:8096/".into(),
            port: crate::config::default_port(),
            instance: String::new(),
            settings: data.join("launcher.json"),
            log: data.join("tray-server.log"),
            data,
            child: None,
            phase: Phase::Stopped,
            status: "Stopped".into(),
            deadline: None,
            last_health: Instant::now(),
            exit_requested: false,
            fail_after_stop: false,
            forced_stop: false,
            welcome: false,
            new_library: None,
            icon,
            own_icon,
            taskbar_created,
            added: false,
        })
    }
    fn nid(&self, hwnd: HWND) -> NOTIFYICONDATAW {
        let mut n: NOTIFYICONDATAW = unsafe { zeroed() };
        n.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        n.hWnd = hwnd;
        n.uID = ICON_ID;
        n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        n.uCallbackMessage = CALLBACK;
        n.hIcon = self.icon;
        let tip = wide(format!("Hambone: {}", self.status));
        let len = tip.len().saturating_sub(1).min(n.szTip.len() - 1);
        n.szTip[..len].copy_from_slice(&tip[..len]);
        n
    }
    fn add_icon(&mut self, hwnd: HWND) -> bool {
        let n = self.nid(hwnd);
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &n) } != 0;
        self.added
    }
    fn update(&mut self, hwnd: HWND, phase: Phase, status: impl Into<String>) {
        self.phase = phase;
        self.status = status.into();
        if self.added {
            let n = self.nid(hwnd);
            unsafe {
                Shell_NotifyIconW(NIM_MODIFY, &n);
            }
        }
    }
    fn fail(&mut self, hwnd: HWND, status: impl Into<String>) {
        let status = status.into();
        self.update(hwnd, Phase::Failed, status.clone());
        message(
            hwnd,
            &format!("{status}\n\nServer log (private): {}", self.log.display()),
            MB_OK | MB_ICONERROR,
        );
    }
    fn setup(&mut self, hwnd: HWND) {
        if self.child.is_some() {
            return;
        }
        let first_run = !self.settings.is_file();
        self.update(hwnd, Phase::Setup, "Configure server");
        match crate::wizard::show(hwnd, &self.data) {
            Ok(true) => {
                self.update(hwnd, Phase::Stopped, "Settings saved");
                self.welcome = first_run;
                self.start(hwnd, false);
                if self.root_ca.is_some() {
                    let _ = crate::wizard::network_info(hwnd, &self.data);
                }
            }
            Ok(false) => self.update(
                hwnd,
                Phase::Stopped,
                "Setup cancelled; use Settings to configure",
            ),
            Err(e) => self.fail(hwnd, e),
        }
    }
    fn own_health(&self) -> bool {
        hambone_media_server::gui_setup::probe_health(
            self.bind,
            self.port,
            self.root_ca.as_deref(),
            Some(&self.instance),
        )
    }
    fn start(&mut self, hwnd: HWND, allow_setup: bool) {
        if self.child.is_some() || self.exit_requested {
            return;
        }
        self.fail_after_stop = false;
        self.forced_stop = false;
        if !self.server.is_file() {
            self.fail(hwnd, "Missing HMS executable.");
            return;
        }
        if !self.settings.is_file() {
            if hambone_media_server::gui_setup::probe_health(
                crate::config::default_bind(),
                crate::config::default_port(),
                None,
                None,
            ) {
                self.fail(hwnd,"An independently launched Hambone is using default port 8096. Stop it before first-run tray setup.");
                return;
            }
            if allow_setup {
                self.setup(hwnd);
            } else {
                self.fail(hwnd, "Setup did not save launcher.json.");
            }
            return;
        }
        let mut config = match Settings::read(&self.settings) {
            Ok(s) => s,
            Err(e) => {
                self.fail(hwnd, e);
                return;
            }
        };
        if TcpListener::bind((config.bind, config.port)).is_err()
            && hambone_media_server::gui_setup::probe_health(
                config.bind,
                config.port,
                config.root_ca().as_deref(),
                None,
            )
        {
            self.port = config.port;
            self.fail(
                hwnd,
                format!(
                    "Another Hambone server is using port {}. This tray does not own it.",
                    config.port
                ),
            );
            return;
        }
        if let Err(e) = config.select_available_port(&self.settings) {
            self.fail(hwnd, e);
            return;
        }
        self.port = config.port;
        self.bind = config.bind;
        self.root_ca = config.root_ca();
        self.url = config.url();
        let settings = match config.args(&self.data) {
            Ok(a) => a,
            Err(e) => {
                self.fail(hwnd, e);
                return;
            }
        };
        match hambone_media_server::gui_setup::has_admin(&self.data) {
            Ok(true) => {}
            Ok(false) if allow_setup => {
                self.setup(hwnd);
                return;
            }
            Ok(false) => {
                self.fail(hwnd, "No local administrator configured.");
                return;
            }
            Err(e) => {
                self.fail(hwnd, format!("Could not check local administrator: {e}"));
                return;
            }
        }
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let marker = self
            .data
            .join(format!("tray-stop-{}-{time}.signal", std::process::id()));
        let stdout = match File::create(&self.log) {
            Ok(f) => f,
            Err(e) => {
                self.fail(hwnd, format!("Could not open local server log: {e}"));
                return;
            }
        };
        let stderr = match stdout.try_clone() {
            Ok(f) => f,
            Err(e) => {
                self.fail(hwnd, format!("Could not open local server log: {e}"));
                return;
            }
        };
        use rand::RngCore;
        let mut nonce = [0u8; 16];
        if rand::rngs::OsRng.try_fill_bytes(&mut nonce).is_err() {
            self.fail(hwnd, "Could not obtain a secure tray instance identifier.");
            return;
        }
        self.instance = nonce.iter().map(|b| format!("{b:02x}")).collect();
        let mut command = Command::new(&self.server);
        command
            .arg("--engine")
            .args(settings)
            .env(STOP_ENV, &marker)
            .env("HAMBONE_TRAY_INSTANCE", &self.instance)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        match Managed::launch(&mut command, Some(marker)) {
            Ok(child) => {
                self.child = Some(child);
                self.deadline = Some(Instant::now() + START_LIMIT);
                self.update(hwnd, Phase::Starting, "Starting local server…");
            }
            Err(e) => self.fail(hwnd, e),
        }
    }
    fn stop(&mut self, hwnd: HWND) {
        if self.phase == Phase::Stopping {
            return;
        }
        let Some(child) = self.child.as_mut() else {
            return;
        };
        if self.phase == Phase::Setup {
            self.forced_stop = true;
            let _ = child.child.kill();
            self.deadline = Some(Instant::now() + Duration::from_secs(5));
        } else if child.signal_stop().is_err() {
            self.forced_stop = true;
            let _ = child.child.kill();
            self.deadline = Some(Instant::now() + Duration::from_secs(5));
        } else {
            self.deadline = Some(Instant::now() + STOP_LIMIT);
        }
        self.update(hwnd, Phase::Stopping, "Stopping…");
    }
    fn request_exit(&mut self, hwnd: HWND) {
        if self.phase == Phase::Setup
            && message(
                hwnd,
                "Cancel the open setup wizard and exit?",
                MB_YESNO | MB_ICONQUESTION,
            ) != IDYES
        {
            return;
        }
        self.exit_requested = true;
        if self.child.is_some() {
            self.stop(hwnd);
        } else {
            self.finish(hwnd);
        }
    }
    fn finish(&mut self, hwnd: HWND) {
        if self.added {
            let n = self.nid(hwnd);
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &n);
            }
            self.added = false;
        }
        unsafe {
            KillTimer(hwnd, TIMER_ID);
            DestroyWindow(hwnd);
        }
    }
    fn tick(&mut self, hwnd: HWND) {
        let exit = match self.child.as_mut() {
            Some(c) => match c.child.try_wait() {
                Ok(result) => result,
                Err(e) => {
                    self.child.take();
                    self.fail(
                        hwnd,
                        format!("Could not determine server process status: {e}"),
                    );
                    if self.exit_requested {
                        self.finish(hwnd);
                    }
                    return;
                }
            },
            None => return,
        };
        if let Some(result) = exit {
            let old = self.phase;
            self.child.take();
            self.deadline = None;
            if self.exit_requested {
                self.finish(hwnd);
                return;
            }
            match old {
                Phase::Setup if result.success() => {
                    self.update(hwnd, Phase::Stopped, "Setup complete");
                    self.start(hwnd, false);
                }
                Phase::Setup => {
                    self.fail(hwnd, "Setup did not complete. Click Start to try again.")
                }
                Phase::Stopping if self.fail_after_stop => {
                    self.fail_after_stop = false;
                    self.fail(hwnd, "Server startup timed out; inspect local server log.");
                }
                Phase::Stopping => {
                    let status = if self.forced_stop {
                        "Stopped (forced)"
                    } else {
                        "Stopped"
                    };
                    self.update(hwnd, Phase::Stopped, status);
                    self.finish_library(hwnd);
                }
                _ => self.fail(
                    hwnd,
                    format!("Server exited ({result}); inspect local log."),
                ),
            }
            return;
        }
        let now = Instant::now();
        match self.phase {
            Phase::Starting if self.own_health() => {
                self.deadline = None;
                self.last_health = now;
                self.update(hwnd, Phase::Running, format!("Running at {}", self.url));
                // Automated GUI tests keep the desktop clear of a browser window.
                if std::mem::take(&mut self.welcome)
                    && std::env::var_os("HAMBONE_NO_BROWSER").is_none()
                {
                    self.browse(hwnd, &format!("{}#welcome", self.url));
                }
            }
            Phase::Starting if self.deadline.is_some_and(|d| now >= d) => {
                self.fail_after_stop = true;
                self.stop(hwnd);
            }
            Phase::Running
                if now.saturating_duration_since(self.last_health) >= Duration::from_secs(3) =>
            {
                self.last_health = now;
                let status = if self.own_health() {
                    format!("Running at {}", self.url)
                } else {
                    "Running, health check not responding".to_string()
                };
                if self.status != status {
                    self.update(hwnd, Phase::Running, status);
                }
            }
            Phase::Stopping if self.deadline.is_some_and(|d| now >= d) => {
                // A long stream may prevent drain. Request a force stop,
                // then poll actual child exit before closing its job.
                if !self.forced_stop {
                    self.forced_stop = true;
                    if let Some(child) = self.child.as_mut() {
                        let _ = child.child.kill();
                    }
                    self.deadline = Some(now + Duration::from_secs(5));
                    self.update(hwnd, Phase::Stopping, "Force-stopping after drain timeout…");
                    return;
                }
                // Last-resort job closure ensures only the owned process tree
                // is terminated even if process status cannot be observed.
                self.child.take();
                self.deadline = None;
                if self.exit_requested {
                    self.finish(hwnd);
                } else if self.fail_after_stop {
                    self.fail_after_stop = false;
                    self.fail(
                        hwnd,
                        "Server startup timed out and was stopped; inspect local server log.",
                    );
                } else {
                    self.update(
                        hwnd,
                        Phase::Stopped,
                        "Managed job closed after stop timeout",
                    );
                    self.finish_library(hwnd);
                }
            }
            _ => {}
        }
    }
    fn open(&self, hwnd: HWND) {
        if self.phase != Phase::Running || !self.own_health() {
            message(
                hwnd,
                "The local server is not ready. Use Start or Status first.",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }
        self.browse(hwnd, &self.url);
    }
    fn browse(&self, hwnd: HWND, url: &str) {
        let verb = wide("open");
        let url = wide(url);
        let result = unsafe {
            ShellExecuteW(
                hwnd,
                verb.as_ptr(),
                url.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            message(
                hwnd,
                "Could not open the default browser.",
                MB_OK | MB_ICONERROR,
            );
        }
    }
    fn show_status(&self, hwnd: HWND) {
        message(hwnd,&format!("{}\n\nDashboard: {}\n\nLocal settings: {}\nLocal server log: {}\n\nThe tray only controls the server it starts.",self.status,self.url,self.settings.display(),self.log.display()),MB_OK|MB_ICONINFORMATION);
    }
    fn toggle_startup(&self, hwnd: HWND) {
        let result = (|| -> Result<(), String> {
            let enabled = startup_enabled()?;
            let prompt = if enabled {
                "Disable automatic launch at Windows sign-in for Hambone?"
            } else {
                "Start Hambone automatically when you sign in to Windows? This registers only this HMS.exe for your Windows user account. You can turn it off here at any time."
            };
            if message(hwnd, prompt, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
                return Ok(());
            }
            startup_set(&self.server, !enabled)?;
            Ok(())
        })();
        if let Err(e) = result {
            message(hwnd, &e, MB_OK | MB_ICONWARNING);
        }
    }
    fn can_add_library(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Stopped | Phase::Failed)
            && self.settings.is_file()
            && !self.exit_requested
    }
    /// Add the folder chosen earlier, then start the server, which scans it.
    fn finish_library(&mut self, hwnd: HWND) {
        let Some(NewLibrary { name, kind, root }) = self.new_library.take() else {
            return;
        };
        let added = hambone_media_server::gui_setup::add_library(&self.data, &name, kind, &root);
        self.start(hwnd, false);
        match added {
            Ok(()) => {
                let scans = hambone_media_server::gui_setup::read_settings(&self.data)
                    .ok()
                    .flatten()
                    .is_some_and(|s| s.scan_interval > 0);
                self.notify(
                    hwnd,
                    &format!("{name} added"),
                    if scans {
                        "Hambone is scanning the folder now."
                    } else {
                        "Automatic scanning is off. Choose Scan library in the dashboard settings."
                    },
                );
            }
            Err(e) => {
                message(
                    hwnd,
                    &format!("That folder was not added.\n\n{e}"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
    }
    fn notify(&self, hwnd: HWND, title: &str, text: &str) {
        if !self.added {
            return;
        }
        let mut n = self.nid(hwnd);
        n.uFlags |= NIF_INFO;
        let title: String = title.chars().take(40).collect();
        for (target, value) in [
            (n.szInfoTitle.as_mut_slice(), title.as_str()),
            (n.szInfo.as_mut_slice(), text),
        ] {
            let value = wide(value);
            let len = value.len().saturating_sub(1).min(target.len() - 1);
            target[..len].copy_from_slice(&value[..len]);
        }
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &n);
        }
    }
    fn action(&mut self, hwnd: HWND, command: usize) {
        // Both the tray menu and WM_COMMAND use the same action/eligibility checks.
        let stopped = self.child.is_none() && !self.exit_requested;
        match command {
            ID_OPEN => self.open(hwnd),
            ID_SETTINGS if stopped => self.setup(hwnd),
            ID_MOBILE if self.settings.is_file() => {
                if let Err(e) = crate::wizard::network_info(hwnd, &self.data) {
                    message(hwnd, &e, MB_OK | MB_ICONWARNING);
                }
            }
            ID_LIBRARY | ID_LIBRARY_MOVIES | ID_LIBRARY_TV | ID_LIBRARY_MUSIC
            | ID_LIBRARY_PHOTOS | ID_LIBRARY_HOME
                if self.can_add_library() =>
            {
                let kind = match command {
                    ID_LIBRARY_MOVIES => "movies",
                    ID_LIBRARY_TV => "tv",
                    ID_LIBRARY_MUSIC => "music",
                    ID_LIBRARY_PHOTOS => "photos",
                    ID_LIBRARY_HOME => "home",
                    _ => "mixed",
                };
                match crate::wizard::choose_library(hwnd, kind) {
                    Ok(Some((name, root))) => {
                        self.new_library = Some(NewLibrary { name, kind, root });
                        // Folders are only added while the server is stopped; tick() continues.
                        if self.child.is_some() {
                            self.stop(hwnd);
                        } else {
                            self.finish_library(hwnd);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        message(hwnd, &e, MB_OK | MB_ICONWARNING);
                    }
                }
            }
            ID_BACKUP if stopped && self.settings.is_file() => {
                if let Err(e) = crate::wizard::backup(hwnd, &self.data) {
                    message(hwnd, &e, MB_OK | MB_ICONWARNING);
                }
            }
            ID_RESTORE if stopped && self.settings.is_file() => {
                match crate::wizard::restore(hwnd, &self.data) {
                    Ok(true) => self.update(hwnd, Phase::Stopped, "Backup restored; start server"),
                    Ok(false) => {}
                    Err(e) => {
                        message(hwnd, &e, MB_OK | MB_ICONWARNING);
                    }
                }
            }
            ID_STARTUP if self.settings.is_file() && !self.exit_requested => {
                self.toggle_startup(hwnd)
            }
            ID_START if stopped => self.start(hwnd, true),
            ID_STOP
                if matches!(self.phase, Phase::Starting | Phase::Running)
                    && !self.exit_requested =>
            {
                self.stop(hwnd)
            }
            ID_STATUS => self.show_status(hwnd),
            ID_EXIT => self.request_exit(hwnd),
            _ => {}
        }
    }
    fn menu(&mut self, hwnd: HWND) {
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        fn append(menu: HMENU, id: usize, label: &str, enabled: bool) {
            unsafe {
                AppendMenuW(
                    menu,
                    MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED },
                    id,
                    wide(label).as_ptr(),
                );
            }
        }
        append(menu, ID_OPEN, "Open Dashboard", true);
        append(
            menu,
            ID_SETTINGS,
            "Settings… (stop server first)",
            self.child.is_none() && !self.exit_requested,
        );
        append(
            menu,
            ID_MOBILE,
            "Mobile access / copy details",
            self.settings.is_file(),
        );
        let can_add = self.can_add_library();
        let library_menu = unsafe { CreatePopupMenu() };
        if library_menu.is_null() {
            append(menu, ID_LIBRARY, "Add library folder…", can_add);
        } else {
            for (id, label) in [
                (ID_LIBRARY, "Mixed media (recommended)"),
                (ID_LIBRARY_MOVIES, "Movies"),
                (ID_LIBRARY_TV, "TV shows"),
                (ID_LIBRARY_MUSIC, "Music"),
                (ID_LIBRARY_PHOTOS, "Photos"),
                (ID_LIBRARY_HOME, "Home videos"),
            ] {
                append(library_menu, id, label, can_add);
            }
            unsafe {
                AppendMenuW(
                    menu,
                    MF_POPUP | if can_add { MF_ENABLED } else { MF_GRAYED },
                    library_menu as usize,
                    wide("Add library folder").as_ptr(),
                );
            }
        }
        append(
            menu,
            ID_BACKUP,
            "Back up database… (stopped)",
            self.child.is_none() && self.settings.is_file() && !self.exit_requested,
        );
        append(
            menu,
            ID_RESTORE,
            "Restore backup… (stopped)",
            self.child.is_none() && self.settings.is_file() && !self.exit_requested,
        );
        let startup = startup_enabled();
        append(
            menu,
            ID_STARTUP,
            if startup.as_ref().is_ok_and(|v| *v) {
                "Disable launch at sign-in…"
            } else {
                "Launch at sign-in…"
            },
            self.settings.is_file() && !self.exit_requested && startup.is_ok(),
        );
        unsafe {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
        append(
            menu,
            ID_START,
            "Start Server",
            self.child.is_none() && !self.exit_requested,
        );
        append(
            menu,
            ID_STOP,
            "Stop Server",
            matches!(self.phase, Phase::Starting | Phase::Running) && !self.exit_requested,
        );
        append(menu, ID_STATUS, "Status / Local Log Location", true);
        unsafe {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }
        append(menu, ID_EXIT, "Exit (stop server)", !self.exit_requested);
        let mut point: POINT = unsafe { zeroed() };
        unsafe {
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                point.x,
                point.y,
                0,
                hwnd,
                null(),
            ) as usize;
            DestroyMenu(menu);
            PostMessageW(hwnd, WM_NULL, 0, 0);
            self.action(hwnd, command);
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.child.take();
        if self.own_icon {
            unsafe {
                DestroyIcon(self.icon);
            }
        }
    }
}

// UI state lives exclusively on the message-loop thread. RefCell::try_borrow_mut
// avoids aliased mutable references during re-entrant native modal menus/dialogs.
thread_local! {static CONTROLLER:RefCell<Option<Controller>>=const{RefCell::new(None)};}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    if msg == WM_QUERYENDSESSION {
        return 1;
    }
    let handled = CONTROLLER.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return msg == WM_CLOSE;
        };
        let Some(c) = borrow.as_mut() else {
            return false;
        };
        if msg == WM_TIMER && w == TIMER_ID {
            c.tick(hwnd);
            true
        } else if msg == CALLBACK {
            match l as u32 {
                WM_RBUTTONUP => c.menu(hwnd),
                WM_LBUTTONDBLCLK => c.open(hwnd),
                _ => {}
            }
            true
        } else if msg == WM_COMMAND && l == 0 {
            c.action(hwnd, w & 0xffff);
            true
        } else if msg == WM_CLOSE {
            c.request_exit(hwnd);
            true
        } else if c.taskbar_created != 0 && msg == c.taskbar_created {
            c.add_icon(hwnd);
            true
        } else {
            false
        }
    });
    if handled {
        0
    } else {
        DefWindowProcW(hwnd, msg, w, l)
    }
}

pub fn run() -> Result<(), String> {
    let _mutex = single_instance()?;
    let controller = Controller::new()?;
    let class = wide("HamboneMediaTrayWindow");
    let hinstance = unsafe { GetModuleHandleW(null()) };
    let mut wc: WNDCLASSW = unsafe { zeroed() };
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = hinstance;
    wc.hIcon = controller.icon;
    wc.lpszClassName = class.as_ptr();
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err(io_error("Could not register tray window"));
    }
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Hambone Media Tray").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(io_error("Could not create tray window"));
    }
    CONTROLLER.with(|cell| {
        *cell.borrow_mut() = Some(controller);
    });
    let added = CONTROLLER.with(|cell| cell.borrow_mut().as_mut().unwrap().add_icon(hwnd));
    if !added {
        unsafe {
            DestroyWindow(hwnd);
        }
        CONTROLLER.with(|cell| {
            cell.borrow_mut().take();
        });
        return Err(
            "Could not add the notification icon. Make sure the Windows taskbar is running.".into(),
        );
    }
    if unsafe { SetTimer(hwnd, TIMER_ID, 500, None) } == 0 {
        CONTROLLER.with(|cell| cell.borrow_mut().as_mut().unwrap().finish(hwnd));
        CONTROLLER.with(|cell| {
            cell.borrow_mut().take();
        });
        return Err(io_error("Could not start tray status timer"));
    }
    CONTROLLER.with(|cell| cell.borrow_mut().as_mut().unwrap().start(hwnd, true));
    let mut msg: MSG = unsafe { zeroed() };
    let result = loop {
        let n = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if n == -1 {
            break Err(io_error("Tray message loop failed"));
        }
        if n == 0 {
            break Ok(());
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };
    CONTROLLER.with(|cell| {
        cell.borrow_mut().take();
    });
    result
}
