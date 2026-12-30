//! Native HWND setup/settings dialog. No console, scripts or password arguments.
use crate::theme::{self, Font, Kind};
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
use windows_sys::core::GUID;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{InvalidateRect, HDC},
    NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    },
    Networking::WinSock::{AF_INET, SOCKADDR_IN},
    Storage::FileSystem::GetDriveTypeW,
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::{
        Controls::Dialogs::{
            GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
            OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
        Controls::{BST_CHECKED, EM_SETREADONLY, EM_SETSEL},
        Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
        Shell::{
            FOLDERID_Videos, SHBrowseForFolderW, SHCreateItemFromParsingName, SHGetKnownFolderPath,
            SHGetPathFromIDListW, ShellExecuteW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
            BROWSEINFOW,
        },
        WindowsAndMessaging::*,
    },
};
use zeroize::{Zeroize, Zeroizing};

const HEADER: i32 = 1000;
const INTRO: i32 = 1001;
const STEP_MEDIA: i32 = 1002;
const HINT_MEDIA: i32 = 1003;
const STEP_ACCOUNT: i32 = 1004;
const HINT_ACCOUNT: i32 = 1005;
const LABEL_PASS: i32 = 1006;
const LABEL_CONFIRM: i32 = 1007;
/// Explanatory text, drawn quieter than labels and headings.
const MUTED: [i32; 7] = [
    INTRO,
    HINT_MEDIA,
    HINT_ACCOUNT,
    SUMMARY,
    DB_INTRO,
    DB_NOTE,
    DB_LABEL,
];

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
const ACCOUNT_CONTROLS: [i32; 6] = [
    STEP_ACCOUNT,
    HINT_ACCOUNT,
    LABEL_PASS,
    LABEL_CONFIRM,
    PASS,
    CONFIRM,
];
/// Text fields that get a drawn frame.
const FIELDS: [i32; 8] = [MEDIA, PASS, CONFIRM, USER, FFMPEG, FFPROBE, PORT, SCAN];
const ADV_LABELS: [i32; 7] = [101, 102, 103, 104, 105, 106, 107];
const ADV_CONTROLS: [i32; 13] = [
    LAN,
    IP,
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
fn update_summary(hwnd: HWND) {
    let scan = text(hwnd, SCAN).map(|s| s.to_string()).unwrap_or_default();
    let updates = match scan.trim() {
        "" | "0" => "New files appear when you scan from the dashboard.".to_owned(),
        "1" => "New files are found every minute.".to_owned(),
        minutes => format!("New files are found every {minutes} minutes."),
    };
    let reach = if checked(hwnd, LAN) {
        "Devices on your home network can connect."
    } else {
        "Only this computer can connect."
    };
    let tools = match (
        path(hwnd, FFMPEG).ok().flatten(),
        path(hwnd, FFPROBE).ok().flatten(),
    ) {
        (Some(_), Some(_)) => "FFmpeg is ready to convert files your browser cannot play.",
        (None, None) => {
            "Most files play as they are; add FFmpeg in More options to convert the rest."
        }
        _ => "FFmpeg needs both of its tools; see More options.",
    };
    set(hwnd, SUMMARY, format!("{updates} {reach} {tools}"));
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
/// Place every control for the current state and size the window to fit.
fn layout(hwnd: HWND, admin_exists: bool, advanced: bool) {
    const LEFT: i32 = 36;
    const WIDTH: i32 = 652;
    unsafe {
        let place = |id: i32, x: i32, y: i32, w: i32, h: i32| {
            SetWindowPos(get(hwnd, id), null_mut(), x, y, w, h, SWP_NOZORDER);
        };
        // Text fields sit inside a drawn frame 10 pixels wider and 6 taller.
        let field = |id: i32, x: i32, y: i32, w: i32| place(id, x + 10, y + 7, w - 20, 20);
        for id in ACCOUNT_CONTROLS {
            ShowWindow(get(hwnd, id), if admin_exists { SW_HIDE } else { SW_SHOW });
        }
        for id in ADV_LABELS.into_iter().chain(ADV_CONTROLS) {
            let show = advanced && !(admin_exists && matches!(id, USER | 101));
            ShowWindow(get(hwnd, id), if show { SW_SHOW } else { SW_HIDE });
        }
        place(HEADER, LEFT, 20, WIDTH, 54);
        place(INTRO, LEFT, 82, WIDTH, 22);
        place(STEP_MEDIA, LEFT, 118, WIDTH, 26);
        place(HINT_MEDIA, LEFT, 145, WIDTH, 22);
        field(MEDIA, LEFT, 172, 530);
        place(MEDIA_BROWSE, 576, 172, 112, 34);
        let mut y = 224;
        if !admin_exists {
            place(STEP_ACCOUNT, LEFT, y, WIDTH, 26);
            place(HINT_ACCOUNT, LEFT, y + 27, WIDTH, 22);
            place(LABEL_PASS, LEFT, y + 54, 316, 20);
            place(LABEL_CONFIRM, 372, y + 54, 316, 20);
            field(PASS, LEFT, y + 76, 316);
            field(CONFIRM, 372, y + 76, 316);
            y += 126;
        }
        place(SUMMARY, LEFT, y, WIDTH, 42);
        y += 50;
        if advanced {
            place(LAN, LEFT, y, WIDTH, 26);
            place(107, LEFT, y + 34, 150, 22);
            place(IP, 190, y + 30, 180, 150);
            place(REGEN, 388, y + 31, 300, 26);
            y += 66;
            if !admin_exists {
                place(101, LEFT, y + 7, 150, 22);
                field(USER, 190, y, 180);
            }
            let (port, scan) = if admin_exists {
                ((LEFT, 150, 190), (300, 310))
            } else {
                ((388, 36, 434), (520, 92))
            };
            place(105, port.0, y + 7, port.1, 22);
            field(PORT, port.2, y, 76);
            place(106, scan.0, y + 7, scan.1, 22);
            field(SCAN, 626, y, 62);
            for (label, id, browse) in [(102, FFMPEG, FF_BROWSE), (103, FFPROBE, FP_BROWSE)] {
                y += 40;
                place(label, LEFT, y + 7, 150, 22);
                field(id, 190, y, 376);
                place(browse, 576, y, 112, 34);
            }
            y += 42;
            place(104, LEFT, y + 5, 150, 22);
            place(ENCODER, 190, y + 2, 180, 150);
            place(CLEAR_TOOLS, 388, y - 1, 140, 32);
            place(GET_TOOLS, 538, y - 1, 150, 32);
            y += 42;
        }
        place(ADVANCED, LEFT - 4, y, 190, 40);
        place(CANCEL, 408, y, 110, 40);
        place(SAVE, 528, y, 160, 40);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: LEFT + WIDTH + LEFT,
            bottom: y + 58,
        };
        AdjustWindowRectEx(&mut r, WS_CAPTION | WS_SYSMENU, 0, WS_EX_DLGMODALFRAME);
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        let (x, top) = centered(width, height);
        SetWindowPos(hwnd, null_mut(), x, top, width, height, SWP_NOZORDER);
        InvalidateRect(hwnd, null(), 1);
    }
}
fn set_advanced(hwnd: HWND, show: bool) {
    set(
        hwnd,
        ADVANCED,
        if show {
            "Fewer options"
        } else {
            "More options"
        },
    );
    let admin_exists = UI.with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut state| {
                state.as_mut().map(|w| {
                    w.advanced = show;
                    w.admin_exists
                })
            })
            .unwrap_or(false)
    });
    layout(hwnd, admin_exists, show);
    update_summary(hwnd);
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
        let c = CreateWindowExW(
            0,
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
            let font = theme::font(match id {
                HEADER => Font::Title,
                STEP_MEDIA | STEP_ACCOUNT => Font::Step,
                _ => Font::Body,
            });
            SendMessageW(c, WM_SETFONT, font as usize, 1);
            if class != "EDIT" {
                theme::apply_to_control(c);
            }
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
        20,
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
        34,
        WS_TABSTOP | BS_OWNERDRAW as u32,
    )
}
/// Pick a folder in the standard Windows file dialog, starting at `start`.
fn choose_folder(hwnd: HWND, caption: &str, start: Option<&Path>) -> Option<PathBuf> {
    match modern_folder_dialog(hwnd, caption, start) {
        Ok(choice) => choice,
        Err(()) => folder_tree(hwnd, caption),
    }
}
/// `Err` means the dialog is unavailable, `Ok(None)` that the user cancelled.
fn modern_folder_dialog(
    hwnd: HWND,
    caption: &str,
    start: Option<&Path>,
) -> Result<Option<PathBuf>, ()> {
    type Object = *mut *const usize;
    const FILE_OPEN_DIALOG: GUID = GUID::from_u128(0xdc1c5a9c_e88a_4dde_a5a1_60f82a20aef7);
    const IID_FILE_OPEN_DIALOG: GUID = GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960);
    const IID_SHELL_ITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
    // Method positions in the documented IFileDialog and IShellItem interfaces.
    const RELEASE: usize = 2;
    const SHOW: usize = 3;
    const SET_OPTIONS: usize = 9;
    const GET_OPTIONS: usize = 10;
    const SET_FOLDER: usize = 12;
    const SET_TITLE: usize = 17;
    const GET_RESULT: usize = 20;
    const GET_DISPLAY_NAME: usize = 5;
    const PICK_FILE_SYSTEM_FOLDERS: u32 = 0x20 | 0x40;
    const FILE_SYSTEM_PATH: i32 = 0x80058000u32 as i32;
    const CANCELLED: i32 = 0x800704c7u32 as i32;
    /// Calls one COM method by its position; the object pointer is passed first.
    macro_rules! call {
        ($object:expr, $index:expr $(, $value:expr => $kind:ty)*) => {{
            let object: Object = $object;
            let method: unsafe extern "system" fn(Object $(, $kind)*) -> i32 =
                std::mem::transmute(*(*object).add($index));
            method(object $(, $value)*)
        }};
    }
    unsafe {
        let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut dialog: Object = null_mut();
        let created = CoCreateInstance(
            &FILE_OPEN_DIALOG,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_FILE_OPEN_DIALOG,
            (&mut dialog as *mut Object).cast(),
        );
        let result = if created < 0 || dialog.is_null() {
            Err(())
        } else {
            let mut options = 0u32;
            call!(dialog, GET_OPTIONS, &mut options => *mut u32);
            let ready = call!(dialog, SET_OPTIONS, options | PICK_FILE_SYSTEM_FOLDERS => u32) >= 0;
            let title = wide(caption);
            call!(dialog, SET_TITLE, title.as_ptr() => *const u16);
            if let Some(start) = start.filter(|p| p.is_dir()) {
                let start = wide(start);
                let mut item: Object = null_mut();
                if SHCreateItemFromParsingName(
                    start.as_ptr(),
                    null_mut(),
                    &IID_SHELL_ITEM,
                    (&mut item as *mut Object).cast(),
                ) >= 0
                    && !item.is_null()
                {
                    call!(dialog, SET_FOLDER, item => Object);
                    call!(item, RELEASE);
                }
            }
            let shown = if ready {
                call!(dialog, SHOW, hwnd => HWND)
            } else {
                -1
            };
            let mut choice = None;
            if shown >= 0 {
                let mut item: Object = null_mut();
                if call!(dialog, GET_RESULT, &mut item => *mut Object) >= 0 && !item.is_null() {
                    let mut name: *mut u16 = null_mut();
                    if call!(item, GET_DISPLAY_NAME, FILE_SYSTEM_PATH => i32, &mut name => *mut *mut u16)
                        >= 0
                        && !name.is_null()
                    {
                        let len = (0..32767).take_while(|n| *name.add(*n) != 0).count();
                        choice = String::from_utf16(std::slice::from_raw_parts(name, len))
                            .ok()
                            .map(PathBuf::from);
                        CoTaskMemFree(name.cast());
                    }
                    call!(item, RELEASE);
                }
            }
            call!(dialog, RELEASE);
            if shown >= 0 || shown == CANCELLED {
                Ok(choice)
            } else {
                Err(())
            }
        };
        if com >= 0 {
            CoUninitialize();
        }
        result
    }
}
fn folder_tree(hwnd: HWND, caption: &str) -> Option<PathBuf> {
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
/// Show `C:\Media` rather than the equivalent stored form `\\?\C:\Media`.
fn plain_path(p: &Path) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') && rest.len() < 240 => rest.into(),
        _ => p.into(),
    }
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
        set(hwnd, MEDIA, plain_path(&s.media));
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
    toggle_network(hwnd);
}
/// Save, or say what to fix and which control to fix it in.
fn save(hwnd: HWND, w: &Wizard) -> Result<(), (i32, String)> {
    let at = |id: i32| move |e: String| (id, e);
    let media = path(hwnd, MEDIA)
        .map_err(at(MEDIA))?
        .ok_or((MEDIA, "Choose the folder that holds your media.".into()))?;
    if !media.is_dir() {
        return Err((
            MEDIA,
            format!(
                "This folder could not be opened:\n{}\n\nCheck the spelling, or choose it with Browse.",
                media.display()
            ),
        ));
    }
    let ffmpeg = path(hwnd, FFMPEG).map_err(at(FFMPEG))?;
    let ffprobe = path(hwnd, FFPROBE).map_err(at(FFPROBE))?;
    let index = unsafe { SendMessageW(get(hwnd, ENCODER), CB_GETCURSEL, 0, 0) };
    let encoder = ["cpu", "nvenc", "qsv", "amf"]
        .get(index as usize)
        .ok_or((ENCODER, "Choose an encoder.".into()))?
        .to_string();
    let port = text(hwnd, PORT)
        .map_err(at(PORT))?
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or((PORT, "The port must be a number from 1 to 65535.".into()))?;
    let scan_interval = text(hwnd, SCAN)
        .map_err(at(SCAN))?
        .parse::<u64>()
        .ok()
        .filter(|p| *p <= 1440)
        .ok_or((SCAN, "Scan minutes must be from 0 (off) to 1440.".into()))?;
    let username = text(hwnd, USER).map_err(at(USER))?;
    let mut password = text(hwnd, PASS).map_err(at(PASS))?;
    let mut confirm = text(hwnd, CONFIRM).map_err(at(CONFIRM))?;
    if !w.admin_exists {
        if username.trim().is_empty() {
            return Err((USER, "Choose a username.".into()));
        }
        if password.len() < 12 {
            return Err((PASS, "Your password needs at least 12 characters.".into()));
        }
        if password.as_str() != confirm.as_str() {
            return Err((CONFIRM, "The two passwords are different.".into()));
        }
    }
    let mut bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let mut tls_cert = None;
    let mut tls_key = None;
    let mut hosts = Vec::new();
    if checked(hwnd, LAN) {
        let ip = text(hwnd, IP)
            .map_err(at(IP))?
            .trim()
            .parse::<Ipv4Addr>()
            .ok()
            .filter(|ip| gui_setup::supported_private_ipv4(*ip))
            .ok_or((
                IP,
                "Enter this computer's address on your home network or private VPN, such as 192.168.1.20.".into(),
            ))?;
        // Check that this actual local interface and port can bind before creating certs.
        std::net::TcpListener::bind((ip,port)).map_err(|_|(IP,"Hambone cannot use that address and port. Check this computer's address, or choose another port.".to_string()))?;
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
            if message(hwnd,"Create a new private HTTPS certificate for this exact local IP? Use private VPN only if already configured and trusted. Install and trust only the public root certificate on your own iPhone. Hambone will not install a VPN or change routing, trust stores or firewall settings.",MB_OKCANCEL|MB_ICONINFORMATION)!=IDOK{return Err((LAN,"The certificate was not created, so nothing was saved.".into()));}
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let directory = w.data.join("certificates").join(format!("{ip}-{stamp}"));
            gui_setup::generate_lan_cert(ip, &directory).map_err(|e| (LAN, e.to_string()))?;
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
    let result = gui_setup::save(&w.data, settings, initial).map_err(|e| (MEDIA, e.to_string()));
    password.zeroize();
    confirm.zeroize();
    // Clear password controls even on failed save; retry requires reentry.
    set(hwnd, PASS, "");
    set(hwnd, CONFIRM, "");
    result
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let muted = MUTED.contains(&GetDlgCtrlID(lparam as HWND));
            return theme::control_color(wparam, lparam, muted);
        }
        WM_DRAWITEM => {
            let kind = match wparam as i32 {
                SAVE => Kind::Primary,
                ADVANCED => Kind::Quiet,
                _ => Kind::Secondary,
            };
            return theme::draw_button(lparam, kind);
        }
        WM_ERASEBKGND => {
            theme::erase(hwnd, wparam as HDC, &FIELDS);
            return 1;
        }
        WM_CLOSE => {
            set(hwnd, PASS, "");
            set(hwnd, CONFIRM, "");
            DestroyWindow(hwnd);
            return 0;
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as i32;
            if FIELDS.contains(&id) {
                match (wparam >> 16) as u32 {
                    EN_SETFOCUS | EN_KILLFOCUS => theme::refresh_field(hwnd, id),
                    EN_CHANGE if matches!(id, SCAN | FFMPEG | FFPROBE) => update_summary(hwnd),
                    _ => {}
                }
                return 0;
            }
            // Enter presses the focused button, or saves from any field. Escape cancels.
            let id = match id {
                IDOK => {
                    let focused = GetDlgCtrlID(GetFocus());
                    if matches!(
                        focused,
                        MEDIA_BROWSE
                            | FF_BROWSE
                            | FP_BROWSE
                            | ADVANCED
                            | CANCEL
                            | CLEAR_TOOLS
                            | GET_TOOLS
                    ) {
                        focused
                    } else {
                        SAVE
                    }
                }
                IDCANCEL => CANCEL,
                other => other,
            };
            match id {
                MEDIA_BROWSE => {
                    if let Some(p) = choose_folder(
                        hwnd,
                        "Choose the folder that holds your media",
                        path(hwnd, MEDIA).ok().flatten().as_deref(),
                    ) {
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
                                update_summary(hwnd);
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
                    update_summary(hwnd);
                }
                CANCEL => {
                    set(hwnd, PASS, "");
                    set(hwnd, CONFIRM, "");
                    DestroyWindow(hwnd);
                }
                SAVE => {
                    let outcome = UI.with(|cell| {
                        cell.try_borrow()
                            .ok()
                            .and_then(|state| state.as_ref().map(|w| save(hwnd, w)))
                    });
                    match outcome {
                        Some(Ok(())) => {
                            UI.with(|cell| {
                                if let Some(w) = cell.borrow_mut().as_mut() {
                                    w.result = true;
                                }
                            });
                            DestroyWindow(hwnd);
                        }
                        Some(Err((control, problem))) => {
                            message(hwnd, &problem, MB_OK | MB_ICONWARNING);
                            // Bring the field to fix into view, keeping everything already typed.
                            if ADV_CONTROLS.contains(&control)
                                && IsWindowVisible(get(hwnd, control)) == 0
                            {
                                set_advanced(hwnd, true);
                            }
                            SetFocus(get(hwnd, control));
                            SendMessageW(get(hwnd, control), EM_SETSEL, 0, -1);
                        }
                        None => {}
                    }
                }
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
    let returning = old.is_some();
    let class = wide("HamboneSetupWindow");
    unsafe {
        let instance = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = zeroed();
        wc.hInstance = instance;
        wc.lpfnWndProc = Some(proc);
        wc.lpszClassName = class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassW(&wc); // existing class registration is harmless
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide(if returning {
                "Hambone settings"
            } else {
                "Set up Hambone"
            })
            .as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            0,
            0,
            724,
            480,
            parent,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("Could not create setup window.".into());
        }
        theme::apply_to_window(hwnd);
        UI.with(|cell| {
            *cell.borrow_mut() = Some(Wizard {
                data: data.into(),
                old,
                admin_exists,
                result: false,
                advanced: false,
            })
        });
        // Created in reading order, which is also the Tab order; layout() places them.
        let label = |id: i32, value: &str| {
            control(hwnd, "STATIC", value, id, 0, 0, 0, 0, 0);
        };
        let toggle = |id: i32, value: &str| {
            let style = WS_TABSTOP | BS_AUTOCHECKBOX as u32;
            control(hwnd, "BUTTON", value, id, 0, 0, 0, 0, style);
        };
        label(
            HEADER,
            if returning {
                "HAMBONE SETTINGS"
            } else {
                "SET UP YOUR CINEMA"
            },
        );
        label(
            INTRO,
            if returning {
                "Changes take effect when Hambone starts again."
            } else {
                "Answer two questions and Hambone starts building your library."
            },
        );
        label(
            STEP_MEDIA,
            if admin_exists {
                "Where is your media?"
            } else {
                "1.  Where is your media?"
            },
        );
        label(
            HINT_MEDIA,
            "Films, shows, music and photos can share one folder. You can add more folders later.",
        );
        edit(hwnd, MEDIA, 0, 0, 0, 0);
        button(hwnd, "Browse…", MEDIA_BROWSE, 0, 0, 0);
        label(STEP_ACCOUNT, "2.  Create your sign-in");
        label(
            HINT_ACCOUNT,
            "Your username is admin. Pick a password with at least 12 characters.",
        );
        label(LABEL_PASS, "Password");
        edit(hwnd, PASS, 0, 0, 0, ES_PASSWORD as u32);
        label(LABEL_CONFIRM, "Password again");
        edit(hwnd, CONFIRM, 0, 0, 0, ES_PASSWORD as u32);
        label(SUMMARY, "");

        // Optional settings stay out of the way until asked for.
        toggle(
            LAN,
            "Watch on your phone and other devices at home (private HTTPS)",
        );
        label(107, "This PC's address");
        control(
            hwnd,
            "COMBOBOX",
            "",
            IP,
            0,
            0,
            0,
            0,
            WS_TABSTOP | CBS_DROPDOWN as u32 | WS_VSCROLL,
        );
        toggle(REGEN, "Make a new phone certificate");
        label(101, "Username");
        edit(hwnd, USER, 0, 0, 0, 0);
        label(105, "Port");
        edit(hwnd, PORT, 0, 0, 0, ES_NUMBER as u32);
        label(
            106,
            if admin_exists {
                "Look for new files every (minutes, 0 is off)"
            } else {
                "Scan minutes"
            },
        );
        edit(hwnd, SCAN, 0, 0, 0, ES_NUMBER as u32);
        label(102, "FFmpeg (optional)");
        edit(hwnd, FFMPEG, 0, 0, 0, 0);
        button(hwnd, "Browse…", FF_BROWSE, 0, 0, 0);
        label(103, "FFprobe (optional)");
        edit(hwnd, FFPROBE, 0, 0, 0, 0);
        button(hwnd, "Browse…", FP_BROWSE, 0, 0, 0);
        label(104, "Video encoder");
        let combo = control(
            hwnd,
            "COMBOBOX",
            "",
            ENCODER,
            0,
            0,
            0,
            0,
            WS_TABSTOP | CBS_DROPDOWNLIST as u32 | WS_VSCROLL,
        );
        for option in ["CPU (default)", "NVIDIA NVENC", "Intel QSV", "AMD AMF"] {
            SendMessageW(combo, CB_ADDSTRING, 0, wide(option).as_ptr() as isize);
        }
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
        button(hwnd, "Clear FFmpeg", CLEAR_TOOLS, 0, 0, 0);
        button(hwnd, "Get FFmpeg…", GET_TOOLS, 0, 0, 0);

        button(hwnd, "More options", ADVANCED, 0, 0, 0);
        button(hwnd, "Cancel", CANCEL, 0, 0, 0);
        button(
            hwnd,
            if returning {
                "Save and start"
            } else {
                "Save and scan"
            },
            SAVE,
            0,
            0,
            0,
        );
        UI.with(|cell| {
            if let Some(w) = cell.borrow().as_ref() {
                fill(hwnd, w);
            }
        });
        set_advanced(hwnd, returning);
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

/// Ask for another media folder. The caller adds it while the server is stopped.
pub fn choose_library(parent: HWND, kind: &str) -> Result<Option<(String, PathBuf)>, String> {
    let label = match kind {
        "mixed" => "media",
        "movies" => "movie",
        "tv" => "TV show",
        "music" => "music",
        "photos" => "photo",
        "home" => "home video",
        _ => return Err("Unsupported library type".into()),
    };
    let caption = format!("Choose a {label} folder to add");
    let Some(root) = choose_folder(parent, &caption, None) else {
        return Ok(None);
    };
    let name = root
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or("Additional library")
        .to_owned();
    let prompt = format!(
        "Add '{name}' to your library?\n\n{}\n\nHambone restarts to scan it, which interrupts anything playing.",
        root.display()
    );
    Ok((message(parent, &prompt, MB_OKCANCEL | MB_ICONQUESTION) == IDOK).then_some((name, root)))
}
const DB_PATH: i32 = 201;
const DB_BROWSE: i32 = 202;
const DB_ACTION: i32 = 203;
const DB_CANCEL: i32 = 204;
const DB_NOTE: i32 = 205;
const DB_LABEL: i32 = 206;
const DB_INTRO: i32 = 207;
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
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            return theme::control_color(w, l, MUTED.contains(&GetDlgCtrlID(l as HWND)));
        }
        WM_DRAWITEM => {
            let primary = w as i32 == DB_ACTION;
            return theme::draw_button(
                l,
                if primary {
                    Kind::Primary
                } else {
                    Kind::Secondary
                },
            );
        }
        WM_ERASEBKGND => {
            theme::erase(hwnd, w as HDC, &[DB_PATH]);
            return 1;
        }
        _ => {}
    }
    if msg == WM_CLOSE {
        DestroyWindow(hwnd);
        return 0;
    }
    if msg != WM_COMMAND {
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let id = match (w & 0xffff) as i32 {
        DB_PATH => {
            if matches!((w >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) {
                theme::refresh_field(hwnd, DB_PATH);
            }
            return 0;
        }
        // Enter presses the focused button only: neither action here should start by accident.
        IDOK => GetDlgCtrlID(GetFocus()),
        IDCANCEL => DB_CANCEL,
        other => other,
    };
    match id {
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
        RegisterClassW(&wc);
        let (width, height) = (672, 366);
        let (x, y) = centered(width, height);
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide(title).as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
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
        theme::apply_to_window(hwnd);
        let label = |id: i32, value: &str, y: i32, h: i32| {
            control(hwnd, "STATIC", value, id, 30, y, 596, h, 0);
        };
        label(
            HEADER,
            if restore {
                "RESTORE A BACKUP"
            } else {
                "BACK UP YOUR LIBRARY"
            },
            18,
            54,
        );
        label(
            DB_INTRO,
            if restore {
                "Choose a Hambone backup. Your current database is kept as well."
            } else {
                "Saves accounts, library details and watch progress. Media files are not copied."
            },
            78,
            22,
        );
        label(
            DB_LABEL,
            if restore { "Backup file" } else { "Save to" },
            112,
            20,
        );
        edit(hwnd, DB_PATH, 40, 141, 454, 0);
        button(hwnd, "Browse…", DB_BROWSE, 514, 134, 112);
        label(
            DB_NOTE,
            "Keep backups private. No media files are changed.",
            184,
            72,
        );
        button(hwnd, "Cancel", DB_CANCEL, 346, 270, 110);
        button(
            hwnd,
            if restore {
                "Restore backup"
            } else {
                "Create backup"
            },
            DB_ACTION,
            466,
            270,
            160,
        );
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
