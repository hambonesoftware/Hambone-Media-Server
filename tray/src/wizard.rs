//! Native HWND setup/settings dialog. No console, scripts or password arguments.
use hambone_media_server::gui_setup::{self, GuiSettings};
use std::{
    cell::{OnceCell, RefCell},
    ffi::OsStr,
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{
        CreateFontW, DeleteObject, GetStockObject, GetSysColor, GetSysColorBrush, SetBkColor,
        SetTextColor, CLIP_DEFAULT_PRECIS, COLOR_GRAYTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
        DEFAULT_CHARSET, DEFAULT_GUI_FONT, DEFAULT_QUALITY, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD,
        HDC, HFONT, OUT_DEFAULT_PRECIS,
    },
    NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    },
    Networking::WinSock::{AF_INET, SOCKADDR_IN},
    Storage::FileSystem::GetDriveTypeW,
    System::{
        Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
            OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        Controls::{BST_CHECKED, EM_SETREADONLY},
        Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, SetFocus},
        Shell::{
            FOLDERID_Videos, SHBrowseForFolderW, SHGetKnownFolderPath, SHGetPathFromIDListW,
            ShellExecuteW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
        },
        WindowsAndMessaging::*,
    },
};
use zeroize::{Zeroize, Zeroizing};

const BRAND_HEADER: i32 = 1000;
struct DialogFonts {
    body: HFONT,
    header: HFONT,
}
impl Drop for DialogFonts {
    fn drop(&mut self) {
        unsafe {
            if !self.body.is_null() {
                DeleteObject(self.body);
            }
            if !self.header.is_null() {
                DeleteObject(self.header);
            }
        }
    }
}
thread_local! { static FONTS:OnceCell<DialogFonts>=const{OnceCell::new()}; }
fn dialog_font(title: bool) -> HFONT {
    FONTS.with(|fonts| {
        let fonts = fonts.get_or_init(|| unsafe {
            let face = wide("Segoe UI");
            let make = |height, weight| {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    DEFAULT_QUALITY as u32,
                    FF_DONTCARE as u32,
                    face.as_ptr(),
                )
            };
            DialogFonts {
                body: make(-15, FW_NORMAL as i32),
                header: make(-24, FW_SEMIBOLD as i32),
            }
        });
        let font = if title { fonts.header } else { fonts.body };
        if font.is_null() {
            unsafe { GetStockObject(DEFAULT_GUI_FONT) as HFONT }
        } else {
            font
        }
    })
}
fn static_color(w: WPARAM, l: LPARAM) -> LRESULT {
    // Use the user's actual Windows colors, including high-contrast themes.
    // Static labels use the same window background instead of gray boxes.
    unsafe {
        let dc = w as HDC;
        SetTextColor(
            dc,
            GetSysColor(if IsWindowEnabled(l as HWND) != 0 {
                COLOR_WINDOWTEXT
            } else {
                COLOR_GRAYTEXT
            }),
        );
        SetBkColor(dc, GetSysColor(COLOR_WINDOW));
        GetSysColorBrush(COLOR_WINDOW) as LRESULT
    }
}

const MEDIA: i32 = 10;
const MEDIA_BROWSE: i32 = 11;
const USER: i32 = 12;
const PASS: i32 = 13;
const CONFIRM: i32 = 14;
const FFMPEG: i32 = 15;
const FF_BROWSE: i32 = 16;
const FFPROBE: i32 = 17;
const FP_BROWSE: i32 = 18;
const ENCODER: i32 = 19;
const PORT: i32 = 20;
const SCAN: i32 = 21;
const LAN: i32 = 22;
const IP: i32 = 23;
const REGEN: i32 = 24;
const SAVE: i32 = 25;
const CANCEL: i32 = 26;
const ADVANCED: i32 = 27;
const SUMMARY: i32 = 28;
const CLEAR_TOOLS: i32 = 29;
const GET_TOOLS: i32 = 30;
const ADV_LABELS: [i32; 6] = [101, 102, 103, 104, 105, 106];
const ADV_CONTROLS: [i32; 11] = [
    USER,
    FFMPEG,
    FF_BROWSE,
    FFPROBE,
    FP_BROWSE,
    ENCODER,
    PORT,
    SCAN,
    REGEN,
    CLEAR_TOOLS,
    GET_TOOLS,
];

/// Read only the standard Windows Videos known folder, respecting user relocation.
fn standard_videos() -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Videos, 0, null_mut(), &mut p) < 0 || p.is_null() {
            return None;
        }
        let mut n = 0usize;
        while n < 32767 && *p.add(n) != 0 {
            n += 1;
        }
        let result = String::from_utf16(std::slice::from_raw_parts(p, n))
            .ok()
            .map(PathBuf::from);
        CoTaskMemFree(p.cast());
        result.filter(|p| p.is_absolute() && p.is_dir())
    }
}
fn local_absolute(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    if !p.is_absolute() {
        return false;
    }
    let letter = match p.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => d,
            _ => return false,
        },
        _ => return false,
    };
    // Exclude UNC/mapped network/removable drives before opening any files.
    let root = wide(format!("{}:\\", letter as char));
    unsafe {
        GetDriveTypeW(root.as_ptr()) == 3 /* DRIVE_FIXED */
    }
}
fn safe_tool_path(p: &Path) -> bool {
    local_absolute(p)
        && !p.components().any(|part| {
            let name = part.as_os_str().to_string_lossy().to_ascii_lowercase();
            matches!(
                name.as_str(),
                "downloads" | "temp" | "tmp" | "temporary internet files" | "inetcache"
            )
        })
}
/// Detect an existing paired installation, never execute it. Ignore relative,
/// network and working-directory PATH entries. Show resulting paths in Advanced.
fn detect_tools() -> Option<(PathBuf, PathBuf)> {
    let mut dirs = Vec::new();
    for (var, tail) in [
        ("ProgramFiles", r"ffmpeg\bin"),
        ("ProgramFiles(x86)", r"ffmpeg\bin"),
        ("LOCALAPPDATA", r"ffmpeg\bin"),
        ("LOCALAPPDATA", r"Microsoft\WinGet\Links"),
        ("USERPROFILE", r"scoop\apps\ffmpeg\current\bin"),
        ("SystemDrive", r"\ffmpeg\bin"),
    ] {
        if let Some(base) = std::env::var_os(var) {
            let mut p = PathBuf::from(base);
            if var == "SystemDrive" {
                p = PathBuf::from(format!("{}{}", p.display(), tail));
            } else {
                p.push(tail);
            }
            dirs.push(p);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let cwd = std::env::current_dir()
        .ok()
        .filter(|p| local_absolute(p))
        .and_then(|p| p.canonicalize().ok());
    for dir in dirs {
        if !safe_tool_path(&dir) {
            continue;
        }
        let Ok(dir) = dir.canonicalize() else {
            continue;
        };
        if !safe_tool_path(&dir) || cwd.as_ref() == Some(&dir) {
            continue;
        }
        let pair = (dir.join("ffmpeg.exe"), dir.join("ffprobe.exe"));
        let (Ok(ff), Ok(fp)) = (pair.0.canonicalize(), pair.1.canonicalize()) else {
            continue;
        };
        if safe_tool_path(&ff)
            && safe_tool_path(&fp)
            && ff.parent() == fp.parent()
            && ff.parent() != cwd.as_deref()
            && fp.parent() != cwd.as_deref()
            && ff.is_file()
            && fp.is_file()
            && ff
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("ffmpeg.exe"))
            && fp
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("ffprobe.exe"))
        {
            return Some((ff, fp));
        }
    }
    None
}
fn update_summary(hwnd: HWND, admin_exists: bool) {
    let user = if admin_exists {
        "existing admin".to_owned()
    } else {
        text(hwnd, USER)
            .map(|s| s.to_string())
            .unwrap_or_else(|_| "admin".into())
    };
    let port = text(hwnd, PORT).map(|s| s.to_string()).unwrap_or_default();
    let scan = text(hwnd, SCAN).map(|s| s.to_string()).unwrap_or_default();
    let encoder = unsafe { SendMessageW(get(hwnd, ENCODER), CB_GETCURSEL, 0, 0) };
    let encoder = ["CPU", "NVIDIA", "Intel", "AMD"]
        .get(encoder as usize)
        .unwrap_or(&"CPU");
    let tools = match (
        path(hwnd, FFMPEG).ok().flatten(),
        path(hwnd, FFPROBE).ok().flatten(),
    ) {
        (Some(_), Some(_)) => "FFmpeg and FFprobe found/configured",
        (None, None) => "Optional FFmpeg tools not configured; direct playback works",
        _ => "One optional conversion tool configured",
    };
    let fallback = if checked(hwnd, LAN) {
        ""
    } else {
        " (auto if busy)"
    };
    set(hwnd,SUMMARY,format!("Account: {user}   |   Port: {port}{fallback}   |   Auto-scan: {scan} min   |   {encoder} encoder\r\n{tools}. Open Advanced to review/change."));
}
fn centered(width: i32, height: i32) -> (i32, i32) {
    unsafe {
        let mut rect: RECT = zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut rect as *mut RECT).cast(), 0) != 0 {
            return (
                rect.left + ((rect.right - rect.left - width) / 2).max(0),
                rect.top + ((rect.bottom - rect.top - height) / 2).max(0),
            );
        }
        (
            ((GetSystemMetrics(SM_CXSCREEN) - width) / 2).max(0),
            ((GetSystemMetrics(SM_CYSCREEN) - height) / 2).max(0),
        )
    }
}
fn set_advanced(hwnd: HWND, show: bool) {
    unsafe {
        for id in ADV_LABELS.into_iter().chain(ADV_CONTROLS) {
            ShowWindow(get(hwnd, id), if show { SW_SHOW } else { SW_HIDE });
        }
        let width = 740;
        let height = if show { 700 } else { 455 };
        let bottom = if show { 625 } else { 365 };
        for (id, x, w) in [(SAVE, 460, 140), (CANCEL, 610, 100)] {
            SetWindowPos(get(hwnd, id), null_mut(), x, bottom, w, 27, SWP_NOZORDER);
        }
        let (x, y) = centered(width, height);
        SetWindowPos(hwnd, null_mut(), x, y, width, height, SWP_NOZORDER);
        SetWindowTextW(
            get(hwnd, ADVANCED),
            wide(if show {
                "Hide advanced settings"
            } else {
                "Advanced settings…"
            })
            .as_ptr(),
        );
    }
    UI.with(|cell| {
        if let Ok(mut state) = cell.try_borrow_mut() {
            if let Some(w) = state.as_mut() {
                w.advanced = show;
                update_summary(hwnd, w.admin_exists);
            }
        }
    });
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn message(hwnd: HWND, text: &str, flags: u32) -> i32 {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(text).as_ptr(),
            wide("Hambone Media Server").as_ptr(),
            flags,
        )
    }
}
fn get(hwnd: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(hwnd, id) }
}
fn set(hwnd: HWND, id: i32, text: impl AsRef<OsStr>) {
    unsafe {
        SetWindowTextW(get(hwnd, id), wide(text).as_ptr());
    }
}
fn checked(hwnd: HWND, id: i32) -> bool {
    unsafe { SendMessageW(get(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}
fn check(hwnd: HWND, id: i32, value: bool) {
    unsafe {
        SendMessageW(
            get(hwnd, id),
            BM_SETCHECK,
            if value { BST_CHECKED as usize } else { 0 },
            0,
        );
    }
}
fn text(hwnd: HWND, id: i32) -> Result<Zeroizing<String>, String> {
    unsafe {
        let control = get(hwnd, id);
        let len = GetWindowTextLengthW(control);
        if !(0..=32767).contains(&len) {
            return Err("Input is too long.".into());
        }
        let mut b = Zeroizing::new(vec![0u16; len as usize + 1]);
        let n = GetWindowTextW(control, b.as_mut_ptr(), b.len() as i32);
        String::from_utf16(&b[..n.max(0) as usize])
            .map(Zeroizing::new)
            .map_err(|_| "Input is not valid Unicode.".into())
    }
}
fn path(hwnd: HWND, id: i32) -> Result<Option<PathBuf>, String> {
    let v = text(hwnd, id)?;
    let v = v.trim().trim_matches('"');
    Ok((!v.is_empty()).then(|| PathBuf::from(v)))
}
fn label(hwnd: HWND, text: &str, x: i32, y: i32, w: i32) -> HWND {
    control(hwnd, "STATIC", text, 0, x, y, w, 25, 0)
}
fn control(
    hwnd: HWND,
    class: &str,
    text_value: &str,
    id: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    style: u32,
) -> HWND {
    unsafe {
        let ex = if class == "EDIT" { WS_EX_CLIENTEDGE } else { 0 };
        let c = CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(text_value).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            w,
            h,
            hwnd,
            id as isize as _,
            GetModuleHandleW(null()),
            null(),
        );
        if !c.is_null() {
            SendMessageW(c, WM_SETFONT, dialog_font(id == BRAND_HEADER) as usize, 1);
        }
        c
    }
}
fn edit(hwnd: HWND, id: i32, x: i32, y: i32, w: i32, style: u32) -> HWND {
    control(
        hwnd,
        "EDIT",
        "",
        id,
        x,
        y,
        w,
        25,
        WS_TABSTOP | ES_AUTOHSCROLL as u32 | style,
    )
}
fn button(hwnd: HWND, text: &str, id: i32, x: i32, y: i32, w: i32) -> HWND {
    control(
        hwnd,
        "BUTTON",
        text,
        id,
        x,
        y,
        w,
        27,
        WS_TABSTOP | BS_PUSHBUTTON as u32,
    )
}
fn choose_folder(hwnd: HWND, caption: &str) -> Option<PathBuf> {
    unsafe {
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut display = [0u16; 260];
        let title = wide(caption);
        let info = BROWSEINFOW {
            hwndOwner: hwnd,
            pidlRoot: null_mut(),
            pszDisplayName: display.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            lpfn: None,
            lParam: 0,
            iImage: 0,
        };
        let item = SHBrowseForFolderW(&info);
        let result = if item.is_null() {
            None
        } else {
            let mut b = [0u16; 260];
            let output = if SHGetPathFromIDListW(item, b.as_mut_ptr()) != 0 {
                Some(PathBuf::from(String::from_utf16_lossy(
                    &b[..b.iter().position(|x| *x == 0).unwrap_or(b.len())],
                )))
            } else {
                None
            };
            CoTaskMemFree(item.cast());
            output
        };
        if com >= 0 {
            CoUninitialize();
        }
        result
    }
}
fn choose_exe(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let mut b = vec![0u16; 32768];
        let filter = wide("Executable files\0*.exe\0All files\0*.*\0");
        let mut info: OPENFILENAMEW = zeroed();
        info.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        info.hwndOwner = hwnd;
        info.lpstrFilter = filter.as_ptr();
        info.lpstrFile = b.as_mut_ptr();
        info.nMaxFile = b.len() as u32;
        info.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut info) == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &b[..b.iter().position(|x| *x == 0).unwrap_or(b.len())],
        )))
    }
}
struct Wizard {
    data: PathBuf,
    old: Option<GuiSettings>,
    admin_exists: bool,
    result: bool,
    advanced: bool,
}
thread_local! {static UI:RefCell<Option<Wizard>>=const{RefCell::new(None)};}
fn toggle_network(hwnd: HWND) {
    unsafe {
        let enable = checked(hwnd, LAN) as i32;
        EnableWindow(get(hwnd, IP), enable);
        EnableWindow(get(hwnd, REGEN), enable);
    }
}
fn private_addresses() -> Vec<Ipv4Addr> {
    // Read the local Windows interface table; no packets, DNS, or remote probes.
    unsafe {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size = 15_000u32;
        for _ in 0..3 {
            if size > 1_048_576 {
                return vec![];
            }
            let mut buffer = vec![0u64; (size as usize + 7) / 8];
            let start = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            let status = GetAdaptersAddresses(AF_INET as u32, flags, null(), start, &mut size);
            if status == 111 {
                continue;
            }
            if status != 0 {
                return vec![];
            }
            let mut result = Vec::new();
            let mut adapter = start;
            while !adapter.is_null() {
                if (*adapter).OperStatus == 1 {
                    let mut addr = (*adapter).FirstUnicastAddress;
                    while !addr.is_null() {
                        let sa = (*addr).Address;
                        if !sa.lpSockaddr.is_null()
                            && sa.iSockaddrLength >= size_of::<SOCKADDR_IN>() as i32
                            && (*sa.lpSockaddr).sa_family == AF_INET
                        {
                            let raw = (*sa.lpSockaddr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr;
                            let ip = Ipv4Addr::from(raw.to_ne_bytes());
                            if gui_setup::supported_private_ipv4(ip) && !result.contains(&ip) {
                                result.push(ip);
                            }
                        }
                        addr = (*addr).Next;
                    }
                }
                adapter = (*adapter).Next;
            }
            return result;
        }
    }
    vec![]
}
fn fill(hwnd: HWND, w: &Wizard) {
    if !w.admin_exists {
        set(hwnd, USER, "admin");
    }
    let ips = private_addresses();
    for ip in &ips {
        unsafe {
            SendMessageW(
                get(hwnd, IP),
                CB_ADDSTRING,
                0,
                wide(ip.to_string()).as_ptr() as isize,
            );
        }
    }
    if ips.len() == 1 {
        set(hwnd, IP, ips[0].to_string());
    }
    if let Some(s) = &w.old {
        set(hwnd, MEDIA, &s.media);
        if let Some(p) = &s.ffmpeg {
            set(hwnd, FFMPEG, p);
        }
        if let Some(p) = &s.ffprobe {
            set(hwnd, FFPROBE, p);
        }
        set(hwnd, PORT, s.port.to_string());
        set(hwnd, SCAN, s.scan_interval.to_string());
        unsafe {
            SendMessageW(
                get(hwnd, ENCODER),
                CB_SETCURSEL,
                ["cpu", "nvenc", "qsv", "amf"]
                    .iter()
                    .position(|x| *x == s.encoder)
                    .unwrap_or(0),
                0,
            );
        }
        check(hwnd, LAN, !s.bind.is_loopback());
        if !s.bind.is_loopback() {
            set(hwnd, IP, s.bind.to_string());
        }
    } else {
        set(hwnd, PORT, "8096");
        set(hwnd, SCAN, "15");
        set(hwnd, USER, "admin");
        if let Some(videos) = standard_videos() {
            set(hwnd, MEDIA, videos);
        }
        if let Some((ff, fp)) = detect_tools() {
            set(hwnd, FFMPEG, ff);
            set(hwnd, FFPROBE, fp);
        }
    }
    if w.admin_exists {
        for id in [USER, PASS, CONFIRM] {
            unsafe {
                EnableWindow(get(hwnd, id), 0);
            }
        }
    }
    toggle_network(hwnd);
    update_summary(hwnd, w.admin_exists);
}
fn save(hwnd: HWND, w: &Wizard) -> Result<(), String> {
    let media = path(hwnd, MEDIA)?.ok_or("Choose your existing primary media folder.")?;
    let ffmpeg = path(hwnd, FFMPEG)?;
    let ffprobe = path(hwnd, FFPROBE)?;
    let index = unsafe { SendMessageW(get(hwnd, ENCODER), CB_GETCURSEL, 0, 0) };
    let encoder = ["cpu", "nvenc", "qsv", "amf"]
        .get(index as usize)
        .ok_or("Choose an encoder.")?
        .to_string();
    let port = text(hwnd, PORT)?
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or("Port must be 1–65535.")?;
    let scan_interval = text(hwnd, SCAN)?
        .parse::<u64>()
        .ok()
        .filter(|p| *p <= 1440)
        .ok_or("Scan interval must be 0–1440.")?;
    let username = text(hwnd, USER)?;
    let mut password = text(hwnd, PASS)?;
    let mut confirm = text(hwnd, CONFIRM)?;
    if !w.admin_exists && (password.as_str() != confirm.as_str() || password.len() < 12) {
        return Err("Passwords must match and be at least 12 bytes.".into());
    }
    let mut bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut tls_cert = None;
    let mut tls_key = None;
    let mut hosts = Vec::new();
    if checked(hwnd, LAN) {
        let ip = text(hwnd, IP)?
            .trim()
            .parse::<Ipv4Addr>()
            .ok()
            .filter(|ip| gui_setup::supported_private_ipv4(*ip))
            .ok_or("Enter the PC's home-network or preconfigured private VPN IPv4 address.")?;
        // Check that this actual local interface and port can bind before creating certs.
        std::net::TcpListener::bind((ip,port)).map_err(|_|"Cannot bind the specified private address/port. Check the PC IP and choose a free port.".to_string())?;
        bind = ip.into();
        hosts = vec![ip.to_string()];
        let reused = w
            .old
            .as_ref()
            .filter(|s| s.bind == bind && !checked(hwnd, REGEN))
            .and_then(|s| Some((s.tls_cert.clone()?, s.tls_key.clone()?)))
            .filter(|(cert, key)| {
                cert.is_file()
                    && key.is_file()
                    && cert
                        .parent()
                        .is_some_and(|p| p.join("hambone-root.cer").is_file())
            });
        let (cert, key) = if let Some(values) = reused {
            values
        } else {
            if message(hwnd,"Create a new private HTTPS certificate for this exact local IP? Use private VPN only if already configured and trusted. Install and trust only the public root certificate on your own iPhone. Hambone will not install a VPN or change routing, trust stores or firewall settings.",MB_OKCANCEL|MB_ICONINFORMATION)!=IDOK{return Err("Certificate creation cancelled.".into());}
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let directory = w.data.join("certificates").join(format!("{ip}-{stamp}"));
            gui_setup::generate_lan_cert(ip, &directory).map_err(|e| e.to_string())?;
            (
                directory.join("server-chain.pem"),
                directory.join("server-key.pem"),
            )
        };
        tls_cert = Some(cert);
        tls_key = Some(key);
    }
    let settings = GuiSettings {
        media,
        port,
        ffmpeg,
        ffprobe,
        encoder,
        scan_interval,
        bind,
        tls_cert,
        tls_key,
        hosts,
    };
    let initial = if w.admin_exists {
        None
    } else {
        Some((username.as_str(), password.as_str()))
    };
    let result = gui_setup::save(&w.data, settings, initial).map_err(|e| e.to_string());
    password.zeroize();
    confirm.zeroize();
    // Clear password controls even on failed save; retry requires reentry.
    set(hwnd, PASS, "");
    set(hwnd, CONFIRM, "");
    result
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CTLCOLORSTATIC => return static_color(wparam, lparam),
        WM_CLOSE => {
            set(hwnd, PASS, "");
            set(hwnd, CONFIRM, "");
            DestroyWindow(hwnd);
            return 0;
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as i32;
            match id {
                MEDIA_BROWSE => {
                    if let Some(p) = choose_folder(hwnd, "Select your primary media directory") {
                        set(hwnd, MEDIA, p);
                    }
                }
                FF_BROWSE => {
                    if let Some(p) = choose_exe(hwnd) {
                        set(hwnd, FFMPEG, p);
                    }
                }
                FP_BROWSE => {
                    if let Some(p) = choose_exe(hwnd) {
                        set(hwnd, FFPROBE, p);
                    }
                }
                LAN => {
                    toggle_network(hwnd);
                    UI.with(|cell| {
                        if let Ok(state) = cell.try_borrow() {
                            if let Some(w) = state.as_ref() {
                                if w.old.is_none() {
                                    let port =
                                        text(hwnd, PORT).map(|s| s.to_string()).unwrap_or_default();
                                    if checked(hwnd, LAN) && port == "8096" {
                                        set(hwnd, PORT, "8443");
                                    } else if !checked(hwnd, LAN) && port == "8443" {
                                        set(hwnd, PORT, "8096");
                                    }
                                }
                                update_summary(hwnd, w.admin_exists);
                            }
                        }
                    });
                }
                ADVANCED => {
                    let show = UI.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|w| w.as_ref().map(|v| !v.advanced))
                            .unwrap_or(false)
                    });
                    set_advanced(hwnd, show);
                }
                GET_TOOLS => {
                    let verb = wide("open");
                    let url = wide("https://ffmpeg.org/download.html");
                    if ShellExecuteW(
                        hwnd,
                        verb.as_ptr(),
                        url.as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    ) as isize
                        <= 32
                    {
                        message(
                            hwnd,
                            "Could not open FFmpeg download information in your browser.",
                            MB_OK | MB_ICONWARNING,
                        );
                    }
                }
                CLEAR_TOOLS => {
                    set(hwnd, FFMPEG, "");
                    set(hwnd, FFPROBE, "");
                    SendMessageW(get(hwnd, ENCODER), CB_SETCURSEL, 0, 0);
                    UI.with(|cell| {
                        if let Ok(state) = cell.try_borrow() {
                            if let Some(w) = state.as_ref() {
                                update_summary(hwnd, w.admin_exists);
                            }
                        }
                    });
                }
                CANCEL => {
                    set(hwnd, PASS, "");
                    set(hwnd, CONFIRM, "");
                    DestroyWindow(hwnd);
                }
                SAVE => UI.with(|cell| {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        if let Some(w) = state.as_mut() {
                            match save(hwnd, w) {
                                Ok(()) => {
                                    w.result = true;
                                    DestroyWindow(hwnd);
                                }
                                Err(e) => {
                                    set(hwnd, PASS, "");
                                    set(hwnd, CONFIRM, "");
                                    message(hwnd, &e, MB_OK | MB_ICONWARNING);
                                }
                            }
                        }
                    }
                }),
                _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
pub fn show(parent: HWND, data: &Path) -> Result<bool, String> {
    let old = gui_setup::read_settings(data).map_err(|e| e.to_string())?;
    let admin_exists = gui_setup::has_admin(data).map_err(|e| e.to_string())?;
    let class = wide("HamboneSetupWindow");
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = instance;
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        RegisterClassW(&wc); // existing class registration is harmless
        let width = 740;
        let height = 455;
        let (x, y) = centered(width, height);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide("Hambone Media Server · Settings").as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            x,
            y,
            width,
            height,
            parent,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("Could not create setup window.".into());
        }
        UI.with(|cell| {
            *cell.borrow_mut() = Some(Wizard {
                data: data.into(),
                old,
                admin_exists,
                result: false,
                advanced: false,
            })
        });
        control(
            hwnd,
            "STATIC",
            "Hambone Media  |  Set up your library",
            BRAND_HEADER,
            20,
            11,
            680,
            32,
            0,
        );
        label(hwnd, "Primary media folder", 20, 54, 180);
        edit(hwnd, MEDIA, 205, 52, 390, 0);
        button(hwnd, "Browse…", MEDIA_BROWSE, 605, 51, 100);
        label(
            hwnd,
            if admin_exists {
                "Administrator already configured; password not required"
            } else {
                "Create your local administrator password (username defaults to admin)"
            },
            20,
            91,
            680,
        );
        label(hwnd, "Password (12+ bytes)", 20, 127, 180);
        edit(hwnd, PASS, 205, 125, 500, ES_PASSWORD as u32);
        label(hwnd, "Confirm password", 20, 162, 180);
        edit(hwnd, CONFIRM, 205, 160, 500, ES_PASSWORD as u32);
        control(hwnd, "STATIC", "", SUMMARY, 20, 200, 685, 45, 0);
        control(
            hwnd,
            "BUTTON",
            "Optional: private HTTPS for iPhone / home network / private VPN",
            LAN,
            20,
            252,
            680,
            28,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        );
        label(hwnd, "Private IPv4 address", 20, 288, 180);
        control(
            hwnd,
            "COMBOBOX",
            "",
            IP,
            205,
            286,
            500,
            150,
            WS_TABSTOP | CBS_DROPDOWN as u32 | WS_VSCROLL,
        );
        label(
            hwnd,
            "Local only by default. Enabling HTTPS requires trusting your public certificate.",
            20,
            322,
            680,
        );
        button(hwnd, "Advanced settings…", ADVANCED, 20, 365, 195);
        button(hwnd, "Save & start", SAVE, 460, 365, 140);
        button(hwnd, "Cancel", CANCEL, 610, 365, 100);

        // Advanced controls retain their original IDs; collapsed on first run.
        control(
            hwnd,
            "STATIC",
            "Username (new accounts only)",
            101,
            20,
            411,
            180,
            25,
            0,
        );
        edit(hwnd, USER, 205, 409, 500, 0);
        control(
            hwnd,
            "STATIC",
            "FFmpeg (optional)",
            102,
            20,
            446,
            180,
            25,
            0,
        );
        edit(hwnd, FFMPEG, 205, 444, 390, 0);
        button(hwnd, "Browse…", FF_BROWSE, 605, 443, 100);
        control(
            hwnd,
            "STATIC",
            "FFprobe (optional)",
            103,
            20,
            481,
            180,
            25,
            0,
        );
        edit(hwnd, FFPROBE, 205, 479, 390, 0);
        button(hwnd, "Browse…", FP_BROWSE, 605, 478, 100);
        control(hwnd, "STATIC", "Encoder", 104, 20, 516, 180, 25, 0);
        let combo = control(
            hwnd,
            "COMBOBOX",
            "",
            ENCODER,
            205,
            513,
            250,
            150,
            WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        );
        for option in ["CPU (default)", "NVIDIA NVENC", "Intel QSV", "AMD AMF"] {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(option).as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
        button(hwnd, "Clear tools", CLEAR_TOOLS, 475, 512, 110);
        button(hwnd, "Get FFmpeg…", GET_TOOLS, 590, 512, 115);
        control(hwnd, "STATIC", "Port", 105, 20, 551, 180, 25, 0);
        edit(hwnd, PORT, 205, 549, 130, ES_NUMBER as u32);
        control(
            hwnd,
            "STATIC",
            "Auto-scan minutes (0 = off)",
            106,
            355,
            551,
            250,
            25,
            0,
        );
        edit(hwnd, SCAN, 605, 549, 100, ES_NUMBER as u32);
        control(
            hwnd,
            "BUTTON",
            "Renew / generate new iPhone trust certificate",
            REGEN,
            20,
            586,
            680,
            25,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        );
        UI.with(|cell| {
            if let Some(w) = cell.borrow().as_ref() {
                fill(hwnd, w);
            }
        });
        set_advanced(hwnd, false);
        EnableWindow(parent, 0);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(get(
            hwnd,
            if !admin_exists && path(hwnd, MEDIA).ok().flatten().is_some() {
                PASS
            } else {
                MEDIA
            },
        ));
        let mut msg: MSG = zeroed();
        while IsWindow(hwnd) != 0 {
            let n = GetMessageW(&mut msg, null_mut(), 0, 0);
            if n <= 0 {
                if n == 0 {
                    PostQuitMessage(msg.wParam as i32);
                }
                break;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(parent, 1);
        let result = UI.with(|cell| cell.borrow_mut().take().is_some_and(|w| w.result));
        Ok(result)
    }
}
fn copy(hwnd: HWND, text: &str) -> bool {
    unsafe {
        let b = wide(text);
        let handle = GlobalAlloc(GMEM_MOVEABLE, b.len() * 2);
        if handle.is_null() {
            return false;
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            windows_sys::Win32::Foundation::GlobalFree(handle);
            return false;
        }
        std::ptr::copy_nonoverlapping(b.as_ptr(), ptr as *mut u16, b.len());
        GlobalUnlock(handle);
        if OpenClipboard(hwnd) == 0 {
            windows_sys::Win32::Foundation::GlobalFree(handle);
            return false;
        }
        EmptyClipboard();
        let ok = !SetClipboardData(13, handle).is_null();
        CloseClipboard();
        if !ok {
            windows_sys::Win32::Foundation::GlobalFree(handle);
        }
        ok
    }
}
pub fn network_info(parent: HWND, data: &Path) -> Result<(), String> {
    let s = gui_setup::read_settings(data)
        .map_err(|e| e.to_string())?
        .ok_or("Save settings first.")?;
    let url = format!(
        "{}://{}:{}/client/",
        if s.tls_cert.is_some() {
            "https"
        } else {
            "http"
        },
        s.bind,
        s.port
    );
    let mut info = format!("Mobile client URL:\n{url}\n\n");
    if let Some(cert) = s.tls_cert {
        let root = cert
            .parent()
            .ok_or("Certificate directory missing.")?
            .join("hambone-root.cer");
        let fingerprint = gui_setup::cert_fingerprint(&root).map_err(|e| e.to_string())?;
        info+=&format!("Transfer ONLY this public root certificate to your own iPhone:\n{}\n\nSHA-256 fingerprint:\n{fingerprint}\n\nInstall the trusted certificate, then enable full trust in Settings > General > About > Certificate Trust Settings. Verify the fingerprint before trusting. Open the HTTPS URL in Safari and use Share > Add to Home Screen. Never transfer server-key.pem. No firewall or router settings were changed.",root.display());
    } else {
        info+="Local-only mode; this address works on this PC only. To connect an iPhone, stop the server, open Settings and explicitly enable private HTTPS.";
    }
    if message(
        parent,
        &format!("{info}\n\nOK copies these details to clipboard. Cancel closes."),
        MB_OKCANCEL | MB_ICONINFORMATION,
    ) == IDOK
        && !copy(parent, &info)
    {
        return Err("Unable to copy details to the clipboard.".into());
    }
    Ok(())
}

pub fn add_library(parent: HWND, data: &Path, kind: &str) -> Result<(), String> {
    let label = match kind {
        "mixed" => "mixed-media",
        "movies" => "movies",
        "tv" => "TV shows",
        "music" => "music",
        "photos" => "photos",
        "home" => "home videos",
        _ => return Err("Unsupported library type".into()),
    };
    let Some(root) = choose_folder(parent, "Choose an additional media library") else {
        return Ok(());
    };
    let name = root
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("Additional library");
    if message(
        parent,
        &format!(
            "Add {label} library '{name}'?

{}",
            root.display()
        ),
        MB_OKCANCEL | MB_ICONQUESTION,
    ) == IDOK
    {
        gui_setup::add_library(data, name, kind, &root).map_err(|e| e.to_string())?;
        message(
            parent,
            "Library added. Start the server and scan using its dashboard.",
            MB_OK | MB_ICONINFORMATION,
        );
    }
    Ok(())
}
const DB_PATH: i32 = 201;
const DB_BROWSE: i32 = 202;
const DB_ACTION: i32 = 203;
const DB_CANCEL: i32 = 204;
const DB_NOTE: i32 = 205;
const DB_LABEL: i32 = 206;
struct DatabaseDialog {
    data: PathBuf,
    restore: bool,
    result: bool,
}
thread_local! { static DB_UI:RefCell<Option<DatabaseDialog>>=const{RefCell::new(None)}; }

fn choose_database_file(hwnd: HWND, restore: bool) -> Option<PathBuf> {
    unsafe {
        let mut buffer = vec![0u16; 32768];
        let initial = wide(
            text(hwnd, DB_PATH)
                .ok()
                .map(|s| s.to_string())
                .unwrap_or_default(),
        );
        if initial.len() <= buffer.len() {
            buffer[..initial.len()].copy_from_slice(&initial);
        }
        let filter = wide("SQLite database\0*.sqlite3\0All files\0*.*\0");
        let extension = wide("sqlite3");
        let title = wide(if restore {
            "Choose a Hambone backup"
        } else {
            "Choose where to save a private backup"
        });
        let mut info: OPENFILENAMEW = zeroed();
        info.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        info.hwndOwner = hwnd;
        info.lpstrFilter = filter.as_ptr();
        info.lpstrTitle = title.as_ptr();
        info.lpstrFile = buffer.as_mut_ptr();
        info.nMaxFile = buffer.len() as u32;
        info.lpstrDefExt = extension.as_ptr();
        info.Flags =
            OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | if restore { OFN_FILEMUSTEXIST } else { 0 };
        let ok = if restore {
            GetOpenFileNameW(&mut info)
        } else {
            GetSaveFileNameW(&mut info)
        };
        if ok == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buffer[..buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len())],
        )))
    }
}
unsafe extern "system" fn database_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_CTLCOLORSTATIC {
        return static_color(w, l);
    }
    if msg == WM_CLOSE {
        DestroyWindow(hwnd);
        return 0;
    }
    if msg != WM_COMMAND {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    match (w&0xffff) as i32 {
        DB_CANCEL => {DestroyWindow(hwnd);},
        DB_BROWSE => DB_UI.with(|cell|{
            if let Ok(state)=cell.try_borrow(){if let Some(state)=state.as_ref(){
                if let Some(chosen)=choose_database_file(hwnd,state.restore){set(hwnd,DB_PATH,chosen);}
            }}
        }),
        DB_ACTION => DB_UI.with(|cell|{
            if let Ok(mut state)=cell.try_borrow_mut(){if let Some(state)=state.as_mut(){
                if state.result {DestroyWindow(hwnd);return;}
                let Some(selected)=path(hwnd,DB_PATH).ok().flatten() else {set(hwnd,DB_NOTE,"Choose a backup file or destination first.");return;};
                if !selected.is_absolute(){set(hwnd,DB_NOTE,"Choose an absolute local path.");return;}
                if state.restore && message(hwnd,"Restore the selected backup?\n\nCurrent accounts, metadata and watch state are replaced by the backup. Current database is retained as a private recovery snapshot; all sessions are invalidated. Media files and launcher settings stay unchanged. The server remains stopped.",MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2)!=IDYES{return;}
                let result=if state.restore {
                    gui_setup::restore_database(&state.data,&selected)
                } else {
                    gui_setup::backup_database(&state.data,&selected).map(|_|selected.clone())
                };
                match result {
                    Ok(retained)=>{
                        state.result=true;
                        // The success outcome belongs in the actual native window,
                        // not in a separate transient message box. Recovery path
                        // remains selectable/copyable, and the user closes explicitly.
                        if state.restore {
                            set(hwnd,DB_LABEL,"Previous database recovery snapshot");
                            set(hwnd,DB_PATH,&retained);
                            set(hwnd,DB_NOTE,"Database restored. Start the server and sign in again. Keep the previous database private.");
                        } else {
                            set(hwnd,DB_NOTE,"Backup saved. Keep the database file private. No media files were changed.");
                        }
                        SendMessageW(get(hwnd,DB_PATH),EM_SETREADONLY,1,0);
                        EnableWindow(get(hwnd,DB_BROWSE),0);
                        set(hwnd,DB_ACTION,"Done");
                        set(hwnd,DB_CANCEL,"Close");
                        SetFocus(get(hwnd,DB_ACTION));
                    },
                    Err(e)=>{
                        let detail=format!("Operation did not complete. {}\nChoose another path or retry.",e);
                        set(hwnd,DB_NOTE,detail);
                    }
                }
            }}
        }),
        _=>return DefWindowProcW(hwnd,msg,w,l)
    }
    0
}
fn database_dialog(parent: HWND, data: &Path, restore: bool) -> Result<bool, String> {
    let title = if restore {
        "Restore a backup"
    } else {
        "Back up your library database"
    };
    let class = wide("HamboneDatabaseWindow");
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = instance;
        wc.lpfnWndProc = Some(database_proc);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        RegisterClassW(&wc);
        let (width, height) = (650, 318);
        let (x, y) = centered(width, height);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide(title).as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            x,
            y,
            width,
            height,
            parent,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("Could not open database window".into());
        }
        DB_UI.with(|cell| {
            *cell.borrow_mut() = Some(DatabaseDialog {
                data: data.to_owned(),
                restore,
                result: false,
            })
        });
        control(hwnd, "STATIC", title, BRAND_HEADER, 20, 10, 600, 32, 0);
        control(
            hwnd,
            "STATIC",
            if restore {
                "Choose an existing private Hambone snapshot. Your current database will be retained."
            } else {
                "Save a private snapshot of accounts, library metadata and watch state; media files are not copied."
            },
            0,
            20,
            47,
            600,
            40,
            0,
        );
        control(
            hwnd,
            "STATIC",
            if restore {
                "Backup file"
            } else {
                "Destination"
            },
            DB_LABEL,
            20,
            93,
            570,
            25,
            0,
        );
        edit(hwnd, DB_PATH, 20, 116, 490, 0);
        button(hwnd, "Browse…", DB_BROWSE, 520, 115, 100);
        control(
            hwnd,
            "STATIC",
            "Keep backups private. No media files are changed.",
            DB_NOTE,
            20,
            153,
            600,
            75,
            0,
        );
        button(
            hwnd,
            if restore {
                "Restore backup"
            } else {
                "Create backup"
            },
            DB_ACTION,
            356,
            240,
            150,
        );
        button(hwnd, "Cancel", DB_CANCEL, 520, 240, 100);
        if !restore {
            let tick = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            set(
                hwnd,
                DB_PATH,
                data.join(format!("hambone-backup-{tick}.sqlite3")),
            );
        }
        EnableWindow(parent, 0);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(get(hwnd, DB_PATH));
        let mut msg: MSG = zeroed();
        while IsWindow(hwnd) != 0 {
            let n = GetMessageW(&mut msg, null_mut(), 0, 0);
            if n <= 0 {
                if n == 0 {
                    PostQuitMessage(msg.wParam as i32);
                }
                break;
            }
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        EnableWindow(parent, 1);
        Ok(DB_UI.with(|cell| cell.borrow_mut().take().is_some_and(|s| s.result)))
    }
}
pub fn backup(parent: HWND, data: &Path) -> Result<(), String> {
    database_dialog(parent, data, false).map(|_| ())
}
pub fn restore(parent: HWND, data: &Path) -> Result<bool, String> {
    database_dialog(parent, data, true)
}
