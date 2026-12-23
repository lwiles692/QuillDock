//! Native WinHTTP updater for Windows: checks GitHub Releases, validates URLs and
//! redirects, downloads SHA256SUMS.txt + installer with progress/cancel, verifies
//! SHA-256 (fail-closed), and launches the installer or reveals the portable EXE.

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use quill_core::update::{
    is_newer_version, is_trusted_download_url, is_trusted_release_page_url, parse_github_release,
    parse_sha256sums, sanitize_asset_filename, should_auto_check, verify_file_sha256, ReleaseInfo,
    UpdateTarget, LATEST_RELEASE_API_URL, RELEASES_PAGE_URL,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts, URL_COMPONENTS,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2,
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_OPTION_SECURE_PROTOCOLS,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP};

use crate::hotkey::{reg_get_string, reg_set_string, to_wide_nul};

pub const CURRENT_VERSION: &str = env!("QUILL_VERSION");
pub const UPDATE_CHECK_DONE_MSG: u32 = WM_APP + 7;
pub const UPDATE_DOWNLOAD_PROGRESS_MSG: u32 = WM_APP + 8;
pub const UPDATE_DOWNLOAD_DONE_MSG: u32 = WM_APP + 9;

const PREF_AUTO_CHECK: &str = "UpdateAutoCheck";
const PREF_LAST_CHECK: &str = "UpdateLastCheck";
const MAX_METADATA_BYTES: usize = 512 * 1024;
const MAX_CHECKSUMS_BYTES: usize = 256 * 1024;
const MAX_REDIRECTS: usize = 5;
const READ_CHUNK_SIZE: usize = 16 * 1024;

pub enum CheckOutcome {
    Available(ReleaseInfo),
    UpToDate,
    Error(String),
}

pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub verifying: bool,
}

pub enum DownloadOutcome {
    Verified {
        path: PathBuf,
        version: String,
        is_installer: bool,
    },
    Cancelled,
    Error {
        message: String,
        release_url: String,
    },
}

pub fn current_target() -> UpdateTarget {
    #[cfg(target_arch = "aarch64")]
    {
        UpdateTarget::WindowsArm64
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        UpdateTarget::WindowsX64
    }
}

pub fn auto_check_enabled() -> bool {
    !matches!(reg_get_string(PREF_AUTO_CHECK).as_deref(), Some("0"))
}

pub fn set_auto_check_enabled(enabled: bool) {
    reg_set_string(PREF_AUTO_CHECK, if enabled { "1" } else { "0" });
}

pub fn last_check_epoch() -> u64 {
    reg_get_string(PREF_LAST_CHECK)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

pub fn set_last_check_epoch(epoch: u64) {
    reg_set_string(PREF_LAST_CHECK, &epoch.to_string());
}

pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn should_run_startup_check() -> bool {
    auto_check_enabled() && should_auto_check(last_check_epoch(), now_epoch_secs())
}

pub fn open_url(url: &str) {
    if !is_trusted_release_page_url(url) && !is_trusted_download_url(url) {
        return;
    }
    let op = w!("open");
    let target = to_wide_nul(url);
    unsafe {
        ShellExecuteW(
            HWND::default(),
            op,
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn launch_installer(path: &Path) -> bool {
    let op = w!("open");
    let file = to_wide_nul(&path.to_string_lossy());
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            op,
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

pub fn reveal_in_explorer(path: &Path) {
    let op = w!("open");
    let exe = w!("explorer.exe");
    let args = to_wide_nul(&format!("/select,\"{}\"", path.to_string_lossy()));
    unsafe {
        ShellExecuteW(
            HWND::default(),
            op,
            exe,
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let _ = PostMessageW(hwnd, msg, WPARAM(0), LPARAM(0));
    }
}

fn updates_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let dir = PathBuf::from(local).join("QuillDock").join("Updates");
        if fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
    }
    let fallback = std::env::temp_dir().join("QuillDockUpdates");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn spawn_check(
    hwnd_raw: isize,
    manual: bool,
    slot: Arc<Mutex<Option<(bool, CheckOutcome)>>>,
) {
    std::thread::spawn(move || {
        let outcome = run_check_sync();
        if let Ok(mut guard) = slot.lock() {
            *guard = Some((manual, outcome));
        }
        post_notify(hwnd_raw, UPDATE_CHECK_DONE_MSG);
    });
}

fn run_check_sync() -> CheckOutcome {
    let (status, body) = match fetch_text(LATEST_RELEASE_API_URL, true, MAX_METADATA_BYTES, None) {
        Ok(res) => res,
        Err(FetchErr::Cancelled) => return CheckOutcome::Error("已取消检查更新。".to_string()),
        Err(FetchErr::Failed(err)) => return CheckOutcome::Error(format!("无法连接到更新服务器：{err}")),
    };
    match status {
        200 => {}
        403 | 429 => {
            return CheckOutcome::Error(
                "GitHub API 请求频率受限，请稍后再试或前往发布页查看。".to_string(),
            )
        }
        404 => return CheckOutcome::Error("未找到正式发布版本，请稍后再试。".to_string()),
        code => return CheckOutcome::Error(format!("检查更新失败（HTTP {code}）。")),
    }
    match parse_github_release(&body, current_target()) {
        Ok(info) => {
            set_last_check_epoch(now_epoch_secs());
            if is_newer_version(CURRENT_VERSION, &info.version) {
                CheckOutcome::Available(info)
            } else {
                CheckOutcome::UpToDate
            }
        }
        Err(err) => CheckOutcome::Error(err),
    }
}

pub fn spawn_download_and_verify(
    hwnd_raw: isize,
    release: ReleaseInfo,
    cancel: Arc<AtomicBool>,
    progress_slot: Arc<Mutex<Option<DownloadProgress>>>,
    done_slot: Arc<Mutex<Option<DownloadOutcome>>>,
) {
    std::thread::spawn(move || {
        let outcome = run_download_sync(hwnd_raw, &release, &cancel, &progress_slot);
        if let Ok(mut guard) = done_slot.lock() {
            *guard = Some(outcome);
        }
        post_notify(hwnd_raw, UPDATE_DOWNLOAD_DONE_MSG);
    });
}

fn run_download_sync(
    hwnd_raw: isize,
    release: &ReleaseInfo,
    cancel: &AtomicBool,
    progress_slot: &Mutex<Option<DownloadProgress>>,
) -> DownloadOutcome {
    let release_url = release.html_url.clone();
    let fail = |msg: String| DownloadOutcome::Error {
        message: msg,
        release_url: release_url.clone(),
    };

    let (Some(raw_name), Some(asset_url), Some(checksums_url)) = (
        release.asset_name.as_deref(),
        release.asset_url.as_deref(),
        release.checksums_url.as_deref(),
    ) else {
        return fail("当前版本缺少安装包或 SHA256SUMS.txt 校验文件，请前往发布页下载。".to_string());
    };

    let Some(filename) = sanitize_asset_filename(raw_name) else {
        return fail("安装包文件名异常，已中止下载。".to_string());
    };
    if !is_trusted_download_url(asset_url) || !is_trusted_download_url(checksums_url) {
        return fail("下载链接不在受信任域名范围内，已中止下载。".to_string());
    }

    if cancel.load(Ordering::Relaxed) {
        return DownloadOutcome::Cancelled;
    }

    let (sum_status, sums_text) =
        match fetch_text(checksums_url, false, MAX_CHECKSUMS_BYTES, Some(cancel)) {
            Ok(res) => res,
            Err(FetchErr::Cancelled) => return DownloadOutcome::Cancelled,
            Err(FetchErr::Failed(err)) => return fail(format!("无法下载 SHA256SUMS.txt：{err}")),
        };
    if sum_status != 200 {
        return fail(format!("下载 SHA256SUMS.txt 失败（HTTP {sum_status}）。"));
    }
    let Some(expected_sha) = parse_sha256sums(&sums_text, &filename) else {
        return fail(format!("SHA256SUMS.txt 中未找到 {filename} 的校验值，已中止下载。"));
    };

    let dest = updates_dir().join(&filename);
    let total_hint = if release.asset_size > 0 {
        Some(release.asset_size)
    } else {
        None
    };

    let mut last_notify = Instant::now();
    let dl_res = download_file(asset_url, &dest, total_hint, cancel, |downloaded, total| {
        let now = Instant::now();
        if now.duration_since(last_notify).as_millis() >= 120
            || total.is_some_and(|t| downloaded >= t)
        {
            last_notify = now;
            if let Ok(mut guard) = progress_slot.lock() {
                *guard = Some(DownloadProgress {
                    downloaded,
                    total,
                    verifying: false,
                });
            }
            post_notify(hwnd_raw, UPDATE_DOWNLOAD_PROGRESS_MSG);
        }
    });

    let actual_bytes = match dl_res {
        Ok(bytes) => bytes,
        Err(DownloadErr::Cancelled) => return DownloadOutcome::Cancelled,
        Err(DownloadErr::Failed(msg)) => return fail(msg),
    };

    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&dest);
        return DownloadOutcome::Cancelled;
    }

    if let Ok(mut guard) = progress_slot.lock() {
        *guard = Some(DownloadProgress {
            downloaded: actual_bytes,
            total: total_hint.or(Some(actual_bytes)),
            verifying: true,
        });
    }
    post_notify(hwnd_raw, UPDATE_DOWNLOAD_PROGRESS_MSG);

    let verify_result = verify_file_sha256(&dest, &expected_sha);
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&dest);
        return DownloadOutcome::Cancelled;
    }

    match verify_result {
        Ok(true) => DownloadOutcome::Verified {
            path: dest,
            version: release.version.clone(),
            is_installer: release.is_installer,
        },
        Ok(false) => {
            let _ = fs::remove_file(&dest);
            fail("SHA-256 校验失败，已删除异常安装包。".to_string())
        }
        Err(err) => {
            let _ = fs::remove_file(&dest);
            fail(format!("校验安装包失败：{err}"))
        }
    }
}

enum FetchErr {
    Cancelled,
    Failed(String),
}

enum DownloadErr {
    Cancelled,
    Failed(String),
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct ParsedUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

fn crack_https_url(url: &str) -> Result<ParsedUrl, String> {
    if !is_trusted_download_url(url) {
        return Err("URL 不在受信任的 GitHub HTTPS 域名范围内".to_string());
    }
    let wide = to_wide_nul(url);
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 2048];
    let mut extra_buf = vec![0u16; 2048];
    let mut parts = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: windows::core::PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };
    unsafe {
        WinHttpCrackUrl(&wide[..wide.len() - 1], 0, &mut parts)
            .map_err(|_| "无法解析下载 URL".to_string())?;
    }
    let host = String::from_utf16_lossy(&host_buf[..parts.dwHostNameLength as usize]);
    let path = String::from_utf16_lossy(&path_buf[..parts.dwUrlPathLength as usize]);
    let extra = String::from_utf16_lossy(&extra_buf[..parts.dwExtraInfoLength as usize]);
    let path_and_query = if path.is_empty() {
        format!("/{extra}")
    } else {
        format!("{path}{extra}")
    };
    Ok(ParsedUrl {
        host,
        port: if parts.nPort == 0 { 443 } else { parts.nPort },
        path_and_query,
    })
}

fn open_session(receive_timeout_ms: i32) -> Result<WinHttpHandle, String> {
    let ua = to_wide_nul(&format!("QuillDock/{CURRENT_VERSION}"));
    let session = unsafe {
        WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err("无法初始化 WinHTTP 会话".to_string());
    }
    let handle = WinHttpHandle(session);
    unsafe {
        let _ = WinHttpSetTimeouts(handle.0, 10_000, 10_000, 15_000, receive_timeout_ms);
        let tls12_13 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        if WinHttpSetOption(
            Some(handle.0),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&tls12_13.to_ne_bytes()),
        )
        .is_err()
        {
            let tls12 = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
            let _ = WinHttpSetOption(
                Some(handle.0),
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                Some(&tls12.to_ne_bytes()),
            );
        }
    }
    Ok(handle)
}

struct OpenResponse {
    _conn: WinHttpHandle,
    req: WinHttpHandle,
    status: u32,
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn send_get_following_redirects(
    session: &WinHttpHandle,
    start_url: &str,
    accept_json: bool,
    cancel: Option<&AtomicBool>,
) -> Result<OpenResponse, FetchErr> {
    let mut url = start_url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        if is_cancelled(cancel) {
            return Err(FetchErr::Cancelled);
        }
        let parsed = crack_https_url(&url).map_err(FetchErr::Failed)?;
        let host_w = to_wide_nul(&parsed.host);
        let path_w = to_wide_nul(&parsed.path_and_query);
        let conn = unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), parsed.port, 0) };
        if conn.is_null() {
            return Err(FetchErr::Failed("无法连接远程主机".to_string()));
        }
        let conn = WinHttpHandle(conn);
        let req = unsafe {
            WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            )
        };
        if req.is_null() {
            return Err(FetchErr::Failed("无法创建 HTTP 请求".to_string()));
        }
        let req = WinHttpHandle(req);
        unsafe {
            let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            let _ = WinHttpSetOption(
                Some(req.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&policy.to_ne_bytes()),
            );
        }
        let headers = if accept_json {
            Some(to_wide_nul(
                "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
            ))
        } else {
            None
        };
        let header_slice = headers.as_ref().map(|v| &v[..v.len() - 1]);
        unsafe {
            WinHttpSendRequest(req.0, header_slice, None, 0, 0, 0)
                .map_err(|_| FetchErr::Failed("发送请求失败".to_string()))?;
            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|_| FetchErr::Failed("接收响应失败".to_string()))?;
        }
        let status = query_status_code(req.0).map_err(FetchErr::Failed)?;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let next = query_header_string(req.0, WINHTTP_QUERY_LOCATION)
                .ok_or_else(|| FetchErr::Failed("重定向响应缺少 Location".to_string()))?;
            if !is_trusted_download_url(&next) {
                return Err(FetchErr::Failed("重定向目标不在受信任域名范围内".to_string()));
            }
            url = next;
            continue;
        }
        return Ok(OpenResponse {
            _conn: conn,
            req,
            status,
        });
    }
    Err(FetchErr::Failed("重定向次数过多".to_string()))
}

fn query_status_code(req: *mut c_void) -> Result<u32, String> {
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|_| "无法读取 HTTP 状态码".to_string())?;
    }
    Ok(status)
}

fn query_header_string(req: *mut c_void, info_level: u32) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    let mut byte_len = (buf.len() * std::mem::size_of::<u16>()) as u32;
    let res = unsafe {
        WinHttpQueryHeaders(
            req,
            info_level,
            PCWSTR::null(),
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut byte_len,
            std::ptr::null_mut(),
        )
    };
    if res.is_err() {
        return None;
    }
    let u16_len = (byte_len as usize / 2).min(buf.len());
    let end = buf[..u16_len].iter().position(|&c| c == 0).unwrap_or(u16_len);
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn query_content_length(req: *mut c_void) -> Option<u64> {
    query_header_string(req, WINHTTP_QUERY_CONTENT_LENGTH)
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
}

fn fetch_text(
    url: &str,
    accept_json: bool,
    max_bytes: usize,
    cancel: Option<&AtomicBool>,
) -> Result<(u32, String), FetchErr> {
    let session = open_session(10_000).map_err(FetchErr::Failed)?;
    let resp = send_get_following_redirects(&session, url, accept_json, cancel)?;
    let mut body = Vec::new();
    let mut chunk = vec![0u8; READ_CHUNK_SIZE];
    loop {
        if is_cancelled(cancel) {
            return Err(FetchErr::Cancelled);
        }
        let mut avail: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(resp.req.0, &mut avail)
                .map_err(|_| FetchErr::Failed("读取响应长度失败".to_string()))?;
        }
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(chunk.len());
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(
                resp.req.0,
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut read,
            )
            .map_err(|_| FetchErr::Failed("读取响应内容失败".to_string()))?;
        }
        if read == 0 {
            break;
        }
        if body.len().saturating_add(read as usize) > max_bytes {
            return Err(FetchErr::Failed("响应内容超出安全上限".to_string()));
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    let text = String::from_utf8(body)
        .map_err(|_| FetchErr::Failed("响应不是有效的 UTF-8 文本".to_string()))?;
    Ok((resp.status, text))
}

fn download_file(
    url: &str,
    dest: &Path,
    total_hint: Option<u64>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<u64, DownloadErr> {
    let session = open_session(10_000).map_err(DownloadErr::Failed)?;
    let resp = send_get_following_redirects(&session, url, false, Some(cancel)).map_err(|e| {
        match e {
            FetchErr::Cancelled => DownloadErr::Cancelled,
            FetchErr::Failed(msg) => DownloadErr::Failed(msg),
        }
    })?;
    if resp.status != 200 {
        return Err(DownloadErr::Failed(format!(
            "安装包下载失败（HTTP {}）。",
            resp.status
        )));
    }
    let total = query_content_length(resp.req.0).or(total_hint);
    let part_path = dest.with_extension(format!(
        "{}.part",
        dest.extension().and_then(|s| s.to_str()).unwrap_or("bin")
    ));
    let mut file = File::create(&part_path)
        .map_err(|e| DownloadErr::Failed(format!("无法创建临时文件：{e}")))?;

    let mut chunk = vec![0u8; READ_CHUNK_SIZE];
    let mut downloaded = 0u64;
    let res = (|| -> Result<(), DownloadErr> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadErr::Cancelled);
            }
            let mut avail: u32 = 0;
            unsafe {
                WinHttpQueryDataAvailable(resp.req.0, &mut avail)
                    .map_err(|_| DownloadErr::Failed("读取安装包数据失败".to_string()))?;
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(chunk.len());
            let mut read: u32 = 0;
            unsafe {
                WinHttpReadData(
                    resp.req.0,
                    chunk.as_mut_ptr() as *mut c_void,
                    to_read as u32,
                    &mut read,
                )
                .map_err(|_| DownloadErr::Failed("下载安装包中断".to_string()))?;
            }
            if read == 0 {
                break;
            }
            file.write_all(&chunk[..read as usize])
                .map_err(|e| DownloadErr::Failed(format!("写入安装包失败：{e}")))?;
            downloaded = downloaded.saturating_add(read as u64);
            on_progress(downloaded, total);
        }
        file.flush()
            .map_err(|e| DownloadErr::Failed(format!("刷新安装包缓冲失败：{e}")))?;
        Ok(())
    })();

    drop(file);
    if let Err(err) = res {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&part_path, dest).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        DownloadErr::Failed(format!("保存安装包失败：{e}"))
    })?;
    Ok(downloaded)
}

pub fn releases_page_url() -> &'static str {
    RELEASES_PAGE_URL
}
