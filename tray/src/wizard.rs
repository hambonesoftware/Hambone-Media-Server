//! Native HWND setup/settings dialog. No console, scripts or password arguments.
use hambone_media_server::gui_setup::{self, GuiSettings};
use std::{
    cell::RefCell,
    ffi::OsStr,
    mem::{size_of, zeroed},
    net::{IpAddr, Ipv4Addr},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetStockObject, COLOR_WINDOW, DEFAULT_GUI_FONT},
    NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    },
    Networking::WinSock::{AF_INET, SOCKADDR_IN},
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
        Controls::BST_CHECKED,
        Input::KeyboardAndMouse::{EnableWindow, SetFocus},
        Shell::{
            SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
            BROWSEINFOW,
        },
        WindowsAndMessaging::*,
    },
};
use zeroize::{Zeroize, Zeroizing};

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
            SendMessageW(c, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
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
                            if ip.is_private() && !result.contains(&ip) {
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
        set(hwnd, SCAN, "0");
        set(hwnd, USER, "admin");
    }
    if w.admin_exists {
        for id in [USER, PASS, CONFIRM] {
            unsafe {
                EnableWindow(get(hwnd, id), 0);
            }
        }
    }
    toggle_network(hwnd);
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
            .filter(|ip| ip.is_private())
            .ok_or("Enter the PC's specific private IPv4 address, e.g. 192.168.1.50.")?;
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
            if message(hwnd,"Create a new private local HTTPS certificate? You must install and explicitly trust only its public root certificate on your iPhone. Hambone will not change trust stores or network/firewall settings.",MB_OKCANCEL|MB_ICONINFORMATION)!=IDOK{return Err("Certificate creation cancelled.".into());}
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
                LAN => toggle_network(hwnd),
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
        let height = 650;
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide("Hambone Media Server · Settings").as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            ((GetSystemMetrics(SM_CXSCREEN) - width) / 2).max(0),
            ((GetSystemMetrics(SM_CYSCREEN) - height) / 2).max(0),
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
            })
        });
        label(
            hwnd,
            "Set up your private media server. Files and accounts stay on this PC.",
            20,
            16,
            680,
        );
        label(hwnd, "Primary media folder", 20, 54, 180);
        edit(hwnd, MEDIA, 205, 52, 390, 0);
        button(hwnd, "Browse…", MEDIA_BROWSE, 605, 51, 100);
        label(
            hwnd,
            if admin_exists {
                "Administrator already configured"
            } else {
                "Create first local administrator"
            },
            20,
            91,
            680,
        );
        label(hwnd, "Username", 20, 127, 180);
        edit(hwnd, USER, 205, 125, 500, 0);
        label(hwnd, "Password (12+ bytes)", 20, 162, 180);
        edit(hwnd, PASS, 205, 160, 500, ES_PASSWORD as u32);
        label(hwnd, "Confirm password", 20, 197, 180);
        edit(hwnd, CONFIRM, 205, 195, 500, ES_PASSWORD as u32);
        label(hwnd, "FFmpeg (optional)", 20, 238, 180);
        edit(hwnd, FFMPEG, 205, 236, 390, 0);
        button(hwnd, "Browse…", FF_BROWSE, 605, 235, 100);
        label(hwnd, "FFprobe (optional)", 20, 273, 180);
        edit(hwnd, FFPROBE, 205, 271, 390, 0);
        button(hwnd, "Browse…", FP_BROWSE, 605, 270, 100);
        label(hwnd, "Encoder", 20, 308, 180);
        let combo = control(
            hwnd,
            "COMBOBOX",
            "",
            ENCODER,
            205,
            305,
            250,
            150,
            WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        );
        for option in ["CPU (default)", "NVIDIA NVENC", "Intel QSV", "AMD AMF"] {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(option).as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
        label(hwnd, "Port", 20, 343, 180);
        edit(hwnd, PORT, 205, 341, 130, ES_NUMBER as u32);
        label(hwnd, "Auto-scan minutes (0 = off)", 355, 343, 250);
        edit(hwnd, SCAN, 605, 341, 100, ES_NUMBER as u32);
        control(
            hwnd,
            "BUTTON",
            "Enable private home-network HTTPS (optional)",
            LAN,
            20,
            382,
            680,
            28,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        );
        label(hwnd, "PC private IPv4 (select/type)", 20, 420, 180);
        control(
            hwnd,
            "COMBOBOX",
            "",
            IP,
            205,
            418,
            500,
            150,
            WS_TABSTOP | CBS_DROPDOWN as u32 | WS_VSCROLL,
        );
        control(
            hwnd,
            "BUTTON",
            "Renew / generate new iPhone trust certificate",
            REGEN,
            205,
            454,
            500,
            25,
            WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        );
        label(
            hwnd,
            "Local only is the default. HTTPS does not open firewall or router ports.",
            20,
            492,
            680,
        );
        label(
            hwnd,
            "Existing databases keep their primary folder and administrator account.",
            20,
            520,
            680,
        );
        button(hwnd, "Save & start", SAVE, 460, 558, 140);
        button(hwnd, "Cancel", CANCEL, 610, 558, 100);
        UI.with(|cell| {
            if let Some(w) = cell.borrow().as_ref() {
                fill(hwnd, w);
            }
        });
        EnableWindow(parent, 0);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(get(hwnd, MEDIA));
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

pub fn add_library(parent: HWND, data: &Path) -> Result<(), String> {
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
            "Add mixed-media library '{name}'?

{}",
            root.display()
        ),
        MB_OKCANCEL | MB_ICONQUESTION,
    ) == IDOK
    {
        gui_setup::add_library(data, name, "mixed", &root).map_err(|e| e.to_string())?;
        message(
            parent,
            "Library added. Start the server and scan using its dashboard.",
            MB_OK | MB_ICONINFORMATION,
        );
    }
    Ok(())
}
pub fn backup(parent: HWND, data: &Path) -> Result<(), String> {
    let destination = unsafe {
        let mut buffer = vec![0u16; 32768];
        let name = wide("hambone-backup.sqlite3");
        buffer[..name.len()].copy_from_slice(&name);
        let filter = wide("SQLite database\0*.sqlite3\0All files\0*.*\0");
        let extension = wide("sqlite3");
        let mut info: OPENFILENAMEW = zeroed();
        info.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        info.hwndOwner = parent;
        info.lpstrFilter = filter.as_ptr();
        info.lpstrFile = buffer.as_mut_ptr();
        info.nMaxFile = buffer.len() as u32;
        info.lpstrDefExt = extension.as_ptr();
        info.Flags = OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetSaveFileNameW(&mut info) == 0 {
            return Ok(());
        }
        PathBuf::from(String::from_utf16_lossy(
            &buffer[..buffer.iter().position(|x| *x == 0).unwrap_or(buffer.len())],
        ))
    };
    gui_setup::backup_database(data, &destination).map_err(|e| e.to_string())?;
    message(
        parent,
        &format!(
            "Local database backup saved. Keep it private:
{}",
            destination.display()
        ),
        MB_OK | MB_ICONINFORMATION,
    );
    Ok(())
}
