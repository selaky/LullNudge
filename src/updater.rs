use std::{
    collections::HashMap,
    ffi::OsStr,
    fmt,
    fs::{self, File},
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
    time::Duration,
};
use windows_sys::Win32::Networking::WinHttp::*;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const STARTUP_CHECK_DELAY_TICKS: u64 = 10 * 10_000_000;
pub const PERIODIC_CHECK_INTERVAL_TICKS: u64 = 12 * 3600 * 10_000_000;

const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/selaky/LullNudge/releases/latest";
const ASSET_NAME: &str = "LullNudge.exe";
const CHECKSUM_ASSET_NAME: &str = "LullNudge.exe.sha256";
const MAX_API_BYTES: usize = 512 * 1024;
const MAX_CHECKSUM_BYTES: usize = 16 * 1024;
const MAX_BINARY_BYTES: usize = 16 * 1024 * 1024;
const MIN_BINARY_BYTES: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 5;
const MISSING_SHA256: &str = "发布信息缺少 SHA-256 校验值，已取消更新";
const INVALID_PE64: &str = "下载的更新包不是有效的 64 位程序，已取消更新";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl Version {
    pub fn current() -> Self {
        Self::parse(CURRENT_VERSION).expect("CARGO_PKG_VERSION must be valid semver")
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        if body.is_empty() || body.contains('-') || body.contains('+') {
            return None;
        }
        let mut parts = body.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next()?.parse::<u32>().ok()?;
        let patch = match parts.next() {
            Some(p) => p.parse::<u32>().ok()?,
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: Version,
    pub download_url: String,
    pub sha256: Option<String>,
    pub checksum_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Checking { manual: bool },
    UpToDate { manual: bool },
    Available(ReleaseInfo),
    Updating(Version),
    ReadyToRestart(ReleaseInfo),
    NoRelease,
    CheckFailed(String),
    UpdateFailed(ReleaseInfo, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    None,
    Changed,
    Restart(PathBuf),
    Error(String),
}

#[derive(Debug)]
enum Request {
    Cleanup,
    Check,
    Install { release: ReleaseInfo, refresh: bool },
}

#[derive(Debug)]
enum Completion {
    Checked(Result<Option<ReleaseInfo>, CheckError>),
    Staged(ReleaseInfo, Result<Option<PathBuf>, String>),
}

#[derive(Debug, PartialEq, Eq)]
enum CheckError {
    NoRelease,
    Failed(String),
}

pub struct Worker {
    state: State,
    requests: mpsc::Sender<Request>,
    completions: mpsc::Receiver<Completion>,
    pending_check: Option<bool>,
}

impl Worker {
    pub fn start(notify: impl Fn() + Send + 'static) -> Self {
        let (requests, incoming) = mpsc::channel::<Request>();
        let (outgoing, completions) = mpsc::channel::<Completion>();
        thread::spawn(move || {
            for request in incoming {
                let completion = match request {
                    Request::Cleanup => {
                        if let Ok(exe) = std::env::current_exe() {
                            cleanup_stale_files(&exe);
                        }
                        continue;
                    }
                    Request::Check => Completion::Checked(check_latest_release()),
                    Request::Install { release, refresh } => {
                        prepare_install(release, refresh, check_latest_release)
                    }
                };
                if outgoing.send(completion).is_err() {
                    break;
                }
                notify();
            }
        });
        Self {
            state: State::Idle,
            requests,
            completions,
            pending_check: None,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn cleanup_after_startup(&self) {
        let _ = self.requests.send(Request::Cleanup);
    }

    pub fn check(&mut self, manual: bool) {
        if matches!(self.state, State::Updating(_) | State::ReadyToRestart(_)) {
            return;
        }
        if manual || !matches!(self.state, State::Available(_)) {
            self.state = State::Checking {
                manual: manual || self.pending_check == Some(true),
            };
        }
        if let Some(pending_manual) = &mut self.pending_check {
            *pending_manual |= manual;
        } else {
            self.pending_check = Some(manual);
            let _ = self.requests.send(Request::Check);
        }
    }

    pub fn install(&mut self) {
        let (release, refresh) = match &self.state {
            State::Available(info) => (info.clone(), false),
            State::UpdateFailed(info, _) => (info.clone(), true),
            _ => return,
        };
        self.state = State::Updating(release.version);
        let _ = self.requests.send(Request::Install { release, refresh });
    }

    pub fn apply_staged_update(&mut self, new_path: &Path) -> Result<PathBuf, String> {
        let result = current_executable().and_then(|exe_path| {
            replace_executable(&exe_path, new_path, |from, to| fs::rename(from, to))?;
            Ok(exe_path)
        });
        if let (Err(err), State::ReadyToRestart(release)) = (&result, &self.state) {
            self.state = State::UpdateFailed(release.clone(), err.clone());
        }
        result
    }

    pub fn poll(&mut self) -> PollOutcome {
        let mut outcome = PollOutcome::None;
        while let Ok(completion) = self.completions.try_recv() {
            match completion {
                Completion::Checked(result) => {
                    let manual = self.pending_check.take() == Some(true);
                    if matches!(self.state, State::Updating(_) | State::ReadyToRestart(_)) {
                        continue;
                    }
                    let state = match result {
                        Ok(Some(release)) => State::Available(release),
                        Ok(None) => State::UpToDate { manual },
                        Err(CheckError::NoRelease) if manual => State::NoRelease,
                        Err(CheckError::Failed(msg)) if manual => State::CheckFailed(msg),
                        Err(CheckError::Failed(_)) if matches!(self.state, State::Available(_)) => {
                            continue;
                        }
                        Err(_) => State::Idle,
                    };
                    if self.state != state {
                        self.state = state;
                        outcome = PollOutcome::Changed;
                    }
                }
                Completion::Staged(info, result) => match result {
                    Ok(Some(new_path)) => {
                        self.state = State::ReadyToRestart(info);
                        outcome = PollOutcome::Restart(new_path);
                    }
                    Ok(None) => {
                        self.state = State::UpToDate { manual: true };
                        outcome = PollOutcome::Changed;
                    }
                    Err(err) => {
                        self.state = State::UpdateFailed(info, err.clone());
                        outcome = PollOutcome::Error(err);
                    }
                },
            }
        }
        outcome
    }
}

fn current_executable() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|err| format!("无法获取当前程序路径：{err}"))
}

fn sibling_artifact_path(exe_path: &Path, suffix: &str) -> PathBuf {
    let mut name = exe_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "LullNudge.exe".into());
    name.push(suffix);
    exe_path.with_file_name(name)
}

fn cleanup_stale_files(exe_path: &Path) {
    let new_path = sibling_artifact_path(exe_path, ".new");
    let _ = fs::remove_file(&new_path);

    let old_path = sibling_artifact_path(exe_path, ".old");
    if !old_path.exists() {
        return;
    }
    for attempt in 0..10 {
        match fs::remove_file(&old_path) {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if attempt < 9 => thread::sleep(Duration::from_millis(200)),
            Err(_) => return,
        }
    }
}

fn check_latest_release() -> Result<Option<ReleaseInfo>, CheckError> {
    let headers = [
        "Accept: application/vnd.github+json",
        "X-GitHub-Api-Version: 2022-11-28",
    ];
    let resp = http_get(LATEST_RELEASE_URL, &headers, MAX_API_BYTES, 15_000)
        .map_err(CheckError::Failed)?;
    match resp.status {
        200 => {
            let text = String::from_utf8(resp.body)
                .map_err(|_| CheckError::Failed("版本信息编码无效".into()))?;
            parse_latest_release(&text, Version::current()).map_err(CheckError::Failed)
        }
        404 => Err(CheckError::NoRelease),
        403 | 429 => Err(CheckError::Failed("GitHub 请求频率受限，请稍后再试".into())),
        code => Err(CheckError::Failed(format!("服务器返回 HTTP {code}"))),
    }
}

fn prepare_install(
    mut release: ReleaseInfo,
    refresh: bool,
    check: impl FnOnce() -> Result<Option<ReleaseInfo>, CheckError>,
) -> Completion {
    if refresh {
        match check() {
            Ok(Some(latest)) => release = latest,
            Ok(None) => return Completion::Staged(release, Ok(None)),
            Err(CheckError::NoRelease) => {
                return Completion::Staged(release, Err("暂无发布".into()));
            }
            Err(CheckError::Failed(err)) => return Completion::Staged(release, Err(err)),
        }
    }
    let result = download_and_stage(&release).map(Some);
    Completion::Staged(release, result)
}

fn release_sha256(info: &ReleaseInfo) -> Result<String, String> {
    if let Some(hash) = info.sha256.as_deref().and_then(normalize_sha256) {
        return Ok(hash);
    }
    let url = info.checksum_url.as_deref().ok_or(MISSING_SHA256)?;
    let resp = http_get(url, &[], MAX_CHECKSUM_BYTES, 15_000)?;
    if resp.status != 200 {
        return Err(format!("下载校验文件失败（HTTP {}）", resp.status));
    }
    let text = String::from_utf8(resp.body).map_err(|_| "校验文件格式无效".to_owned())?;
    parse_sha256_text(&text).ok_or_else(|| MISSING_SHA256.to_owned())
}

fn download_and_stage(info: &ReleaseInfo) -> Result<PathBuf, String> {
    let expected_sha = release_sha256(info)?;
    let resp = http_get(&info.download_url, &[], MAX_BINARY_BYTES, 60_000)?;
    if resp.status != 200 {
        return Err(format!("下载更新包失败（HTTP {}）", resp.status));
    }
    validate_pe_binary(&resp.body, &expected_sha)?;
    stage_executable(&current_executable()?, &resp.body)
}

fn validate_pe_binary(bytes: &[u8], expected_sha256: &str) -> Result<(), String> {
    if bytes.len() < MIN_BINARY_BYTES || !bytes.starts_with(b"MZ") {
        return Err(INVALID_PE64.into());
    }
    let pe_offset = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
    let pe = bytes.get(pe_offset..).ok_or(INVALID_PE64)?;
    if pe_offset < 0x40
        || pe.len() < 24
        || !pe.starts_with(b"PE\0\0")
        || u16::from_le_bytes([pe[4], pe[5]]) != 0x8664
    {
        return Err(INVALID_PE64.into());
    }
    let optional_size = u16::from_le_bytes([pe[20], pe[21]]) as usize;
    if optional_size < 112
        || pe.len() < 24 + optional_size
        || u16::from_le_bytes([pe[24], pe[25]]) != 0x20b
    {
        return Err(INVALID_PE64.into());
    }
    if !sha256_hex(bytes).eq_ignore_ascii_case(expected_sha256) {
        return Err("更新文件校验不通过，已中止安装".into());
    }
    Ok(())
}

fn stage_executable(exe_path: &Path, new_bytes: &[u8]) -> Result<PathBuf, String> {
    let new_path = sibling_artifact_path(exe_path, ".new");
    let mut file = File::create(&new_path)
        .map_err(|e| format!("无法写入更新临时文件（{}）：{e}", new_path.display()))?;
    let saved = file.write_all(new_bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = saved {
        let _ = fs::remove_file(&new_path);
        return Err(format!("保存更新临时文件失败：{err}"));
    }
    Ok(new_path)
}

fn replace_executable(
    exe_path: &Path,
    new_path: &Path,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let old_path = sibling_artifact_path(exe_path, ".old");
    // Replace any stale backup in the rename; if the source is missing, keep the backup.
    if let Err(err) = rename(exe_path, &old_path) {
        let _ = fs::remove_file(new_path);
        return Err(format!("无法替换当前程序文件：{err}"));
    }

    if let Err(err) = rename(new_path, exe_path) {
        let rollback = rename(&old_path, exe_path);
        let _ = fs::remove_file(new_path);
        return Err(match rollback {
            Ok(()) => format!("替换程序文件失败，已恢复原版本：{err}"),
            Err(rollback_err) => format!(
                "替换程序文件失败（{err}），且自动恢复失败（{rollback_err}）。原程序备份在：{}",
                old_path.display()
            ),
        });
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// WinHTTP HTTPS client (uses Windows system proxy & Schannel TLS)
// ---------------------------------------------------------------------------

struct HttpResponse {
    status: u32,
    body: Vec<u8>,
}

enum HttpResult {
    Response(HttpResponse),
    Redirect(String),
}

#[derive(Debug, PartialEq, Eq)]
struct HttpsUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_https_url(raw: &str) -> Result<HttpsUrl, String> {
    let raw = raw.trim().split('#').next().unwrap_or_default();
    if raw
        .bytes()
        .any(|b| b.is_ascii_control() || matches!(b, b' ' | b'\\'))
    {
        return Err("更新地址格式无效".into());
    }
    let (_, rest) = raw
        .split_once("://")
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("https"))
        .ok_or_else(|| "仅支持 HTTPS 更新地址".to_owned())?;
    let (authority, target) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            let port = p
                .parse::<u16>()
                .map_err(|_| "更新地址端口无效".to_owned())?;
            (h, port)
        }
        None => (authority, 443),
    };
    if !host.split('.').all(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) {
        return Err("更新地址格式无效".into());
    }
    Ok(HttpsUrl {
        host: host.to_ascii_lowercase(),
        port,
        path_and_query: if target.starts_with('/') {
            target.to_owned()
        } else {
            format!("/{target}")
        },
    })
}

fn is_allowed_github_host(host: &str) -> bool {
    host == "github.com"
        || host.ends_with(".github.com")
        || host.ends_with(".githubusercontent.com")
}

fn trusted_update_url(raw: &str) -> Result<HttpsUrl, String> {
    let url = parse_https_url(raw)?;
    if !is_allowed_github_host(&url.host) {
        return Err(format!("拒绝访问不受信任的更新域名：{}", url.host));
    }
    Ok(url)
}

fn resolve_redirect(base: &HttpsUrl, location: &str) -> Result<HttpsUrl, String> {
    let location = location.trim();
    if location.is_empty() {
        return Err("更新跳转地址为空".into());
    }
    let location = location.split('#').next().unwrap_or_default();
    let raw = if location.starts_with("//") {
        format!("https:{location}")
    } else if location
        .split(['/', '?'])
        .next()
        .is_some_and(|part| part.contains(':'))
    {
        location.to_owned()
    } else {
        let (base_path, _) = split_query(&base.path_and_query);
        let target = if location.is_empty() {
            base.path_and_query.clone()
        } else if location.starts_with('/') {
            location.to_owned()
        } else if location.starts_with('?') {
            format!("{base_path}{location}")
        } else {
            let dir = base_path.rsplit_once('/').map_or("", |(dir, _)| dir);
            format!("{dir}/{location}")
        };
        format!("https://{}:{}{target}", base.host, base.port)
    };
    let mut next = parse_https_url(&raw)?;
    if !is_allowed_github_host(&next.host) {
        let host = &next.host;
        return Err(format!("更新跳转至不受信任的域名：{host}"));
    }

    let (path, query) = split_query(&next.path_and_query);
    let mut segments = Vec::new();
    for part in path[1..].split('/') {
        match part {
            "." => (),
            ".." => {
                segments.pop();
            }
            _ => segments.push(part),
        }
    }
    let mut path_and_query = format!("/{}", segments.join("/"));
    if (path.ends_with("/.") || path.ends_with("/..")) && !segments.is_empty() {
        path_and_query.push('/');
    }
    path_and_query.push_str(query);
    next.path_and_query = path_and_query;
    Ok(next)
}

fn split_query(target: &str) -> (&str, &str) {
    target.split_at(target.find('?').unwrap_or(target.len()))
}

struct WinHttpHandle(*mut core::ffi::c_void);

impl WinHttpHandle {
    fn new(raw: *mut core::ffi::c_void, op: &str) -> Result<Self, String> {
        if raw.is_null() {
            Err(format!("{op} 失败：{}", std::io::Error::last_os_error()))
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn http_get(
    url: &str,
    extra_headers: &[&str],
    max_bytes: usize,
    receive_timeout_ms: i32,
) -> Result<HttpResponse, String> {
    let parsed = trusted_update_url(url)?;
    let agent = wide(format!("LullNudge/{CURRENT_VERSION}"));
    let session = unsafe {
        let mut raw_session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if raw_session.is_null() {
            raw_session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        let session = WinHttpHandle::new(raw_session, "初始化网络会话")?;
        if WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, receive_timeout_ms) == 0 {
            return Err(format!("设置网络超时失败：{}", io::Error::last_os_error()));
        }
        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        if WinHttpSetOption(
            session.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast(),
            size_of::<u32>() as u32,
        ) == 0
        {
            return Err(format!("禁止自动跳转失败：{}", io::Error::last_os_error()));
        }
        session
    };

    follow_redirects(parsed, extra_headers, |url, headers| {
        http_get_once(&session, url, headers, max_bytes)
    })
}

fn follow_redirects(
    mut parsed: HttpsUrl,
    mut headers: &[&str],
    mut get: impl FnMut(&HttpsUrl, &[&str]) -> Result<HttpResult, String>,
) -> Result<HttpResponse, String> {
    for redirects in 0..=MAX_REDIRECTS {
        match get(&parsed, headers)? {
            HttpResult::Response(response) => return Ok(response),
            HttpResult::Redirect(location) if redirects < MAX_REDIRECTS => {
                let next = resolve_redirect(&parsed, &location)?;
                if next.host != parsed.host || next.port != parsed.port {
                    headers = &[];
                }
                parsed = next;
            }
            HttpResult::Redirect(_) => break,
        }
    }
    Err("更新跳转次数过多，已取消下载".into())
}

fn http_get_once(
    session: &WinHttpHandle,
    parsed: &HttpsUrl,
    extra_headers: &[&str],
    max_bytes: usize,
) -> Result<HttpResult, String> {
    let host_w = wide(&parsed.host);
    let path_w = wide(&parsed.path_and_query);
    let verb_w = wide("GET");

    unsafe {
        let connect = WinHttpHandle::new(
            WinHttpConnect(session.0, host_w.as_ptr(), parsed.port, 0),
            "连接 GitHub",
        )?;
        let request = WinHttpHandle::new(
            WinHttpOpenRequest(
                connect.0,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
            ),
            "创建网络请求",
        )?;

        for header in extra_headers {
            let header_w = wide(header);
            let ok = WinHttpAddRequestHeaders(
                request.0,
                header_w.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
            if ok == 0 {
                return Err(format!(
                    "设置请求头失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
        }

        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 {
            return Err(format!(
                "发送网络请求失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        if WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return Err(format!(
                "接收服务器响应失败：{}",
                std::io::Error::last_os_error()
            ));
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut status_len,
            null_mut(),
        ) == 0
        {
            return Err(format!(
                "读取 HTTP 状态码失败：{}",
                std::io::Error::last_os_error()
            ));
        }

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return redirect_location(&request).map(HttpResult::Redirect);
        }

        let mut body = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            ) == 0
            {
                return Err(format!(
                    "读取响应内容失败：{}",
                    std::io::Error::last_os_error()
                ));
            }
            if read == 0 {
                break;
            }
            if body.len() + read as usize > max_bytes {
                return Err("下载内容超出允许大小上限".into());
            }
            body.extend_from_slice(&buf[..read as usize]);
        }

        Ok(HttpResult::Response(HttpResponse { status, body }))
    }
}

fn redirect_location(request: &WinHttpHandle) -> Result<String, String> {
    let mut len = 0;
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_LOCATION,
            null(),
            null_mut(),
            &mut len,
            null_mut(),
        );
        let mut buf = vec![0u16; len as usize / 2];
        if len == 0
            || WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_LOCATION,
                null(),
                buf.as_mut_ptr().cast(),
                &mut len,
                null_mut(),
            ) == 0
        {
            return Err(format!(
                "读取更新跳转地址失败：{}",
                io::Error::last_os_error()
            ));
        }
        String::from_utf16(&buf[..len as usize / 2]).map_err(|_| "更新跳转地址格式无效".into())
    }
}

// ---------------------------------------------------------------------------
// Release JSON parsing
// ---------------------------------------------------------------------------

fn parse_latest_release(text: &str, current: Version) -> Result<Option<ReleaseInfo>, String> {
    let root = parse_json(text)?;
    let obj = root
        .as_object()
        .ok_or_else(|| "GitHub 响应不是有效的 JSON 对象".to_owned())?;
    let tag = obj
        .get("tag_name")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "发布信息中缺少 tag_name".to_owned())?;
    let version = Version::parse(tag).ok_or_else(|| format!("无法识别版本号标签：{tag}"))?;
    if version <= current {
        return Ok(None);
    }

    let assets = obj
        .get("assets")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| "发布信息中缺少附件列表".to_owned())?;

    let mut download_url = None;
    let mut sha256 = None;
    let mut checksum_url = None;

    for asset in assets {
        let Some(asset_obj) = asset.as_object() else {
            continue;
        };
        let Some(name) = asset_obj.get("name").and_then(JsonValue::as_str) else {
            continue;
        };
        let Some(url) = asset_obj
            .get("browser_download_url")
            .and_then(JsonValue::as_str)
        else {
            continue;
        };
        if name.eq_ignore_ascii_case(ASSET_NAME) {
            trusted_update_url(url)?;
            download_url = Some(url.to_owned());
            sha256 = asset_obj
                .get("digest")
                .and_then(JsonValue::as_str)
                .and_then(|digest| {
                    digest
                        .strip_prefix("sha256:")
                        .or_else(|| digest.strip_prefix("SHA256:"))
                })
                .and_then(normalize_sha256);
        } else if name.eq_ignore_ascii_case(CHECKSUM_ASSET_NAME) {
            trusted_update_url(url)?;
            checksum_url = Some(url.to_owned());
        }
    }

    let download_url =
        download_url.ok_or_else(|| format!("版本 v{version} 尚未上传 {ASSET_NAME}"))?;

    Ok(Some(ReleaseInfo {
        version,
        download_url,
        sha256,
        checksum_url,
    }))
}

fn parse_sha256_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let candidate = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed);
    normalize_sha256(candidate.split_whitespace().next()?)
}

fn normalize_sha256(hash: &str) -> Option<String> {
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

// Minimal spec-compliant JSON parser for GitHub Releases API responses.
#[derive(Debug, PartialEq)]
enum JsonValue {
    Null,
    Bool(bool),
    Number,
    String(String),
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

impl JsonValue {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_object(&self) -> Option<&HashMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }
}

fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err("JSON 末尾存在多余内容".into());
    }
    Ok(value)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\n' | b'\r' | b'\t') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonValue, String> {
        if depth > 64 {
            return Err("JSON 嵌套过深".into());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => self.expect_bytes(b"true").map(|()| JsonValue::Bool(true)),
            Some(b'f') => self
                .expect_bytes(b"false")
                .map(|()| JsonValue::Bool(false)),
            Some(b'n') => self.expect_bytes(b"null").map(|()| JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.skip_number().map(|()| JsonValue::Number),
            _ => Err("JSON 语法无效".into()),
        }
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + expected.len()) == Some(expected) {
            self.pos += expected.len();
            Ok(())
        } else {
            Err("JSON 关键字无效".into())
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        let mut map = HashMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err("JSON 对象键必须是字符串".into());
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("JSON 对象缺少冒号".into());
            }
            self.pos += 1;
            let value = self.parse_value(depth)?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => return Err("JSON 对象未正常结束".into()),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value(depth)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err("JSON 数组未正常结束".into()),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos).ok_or("JSON 转义字符不完整")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err("JSON Unicode 代理项不完整".into());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("JSON Unicode 代理项无效".into());
                            }
                            let combined =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            out.push(char::from_u32(combined).ok_or("JSON Unicode 码点无效")?);
                        } else {
                            out.push(char::from_u32(code as u32).ok_or("JSON Unicode 码点无效")?);
                        }
                    }
                    _ => return Err("JSON 转义序列无效".into()),
                }
            } else if b < 0x20 {
                return Err("JSON 字符串包含非法控制字符".into());
            } else {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && self.bytes[self.pos] != b'"'
                    && self.bytes[self.pos] != b'\\'
                    && self.bytes[self.pos] >= 0x20
                {
                    self.pos += 1;
                }
                let slice = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| "JSON 字符串 UTF-8 无效".to_owned())?;
                out.push_str(slice);
            }
        }
        Err("JSON 字符串未闭合".into())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let hex = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or("JSON \\u 转义长度不足")?;
        let s = std::str::from_utf8(hex).map_err(|_| "JSON \\u 转义无效".to_owned())?;
        let val = u16::from_str_radix(s, 16).map_err(|_| "JSON \\u 十六进制无效".to_owned())?;
        self.pos += 4;
        Ok(val)
    }

    fn skip_number(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let start = self.pos;
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        if self.pos == start {
            return Err("JSON 数字无效".into());
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err("JSON 小数无效".into());
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err("JSON 指数无效".into());
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust FIPS 180-4 SHA-256 (zero external crate dependencies)
// ---------------------------------------------------------------------------

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity((data.len() + 9).div_ceil(64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn release(version: &str) -> ReleaseInfo {
        ReleaseInfo {
            version: Version::parse(version).unwrap(),
            download_url: format!(
                "https://github.com/selaky/LullNudge/releases/download/v{version}/LullNudge.exe"
            ),
            sha256: None,
            checksum_url: None,
        }
    }

    fn worker_channels() -> (Worker, mpsc::Receiver<Request>, mpsc::Sender<Completion>) {
        let (requests, incoming) = mpsc::channel();
        let (outgoing, completions) = mpsc::channel();
        (
            Worker {
                state: State::Idle,
                requests,
                completions,
                pending_check: None,
            },
            incoming,
            outgoing,
        )
    }

    fn pe64() -> Vec<u8> {
        let mut payload = vec![0u8; MIN_BINARY_BYTES];
        payload[..2].copy_from_slice(b"MZ");
        payload[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        payload[0x80..0x84].copy_from_slice(b"PE\0\0");
        payload[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        payload[0x94..0x96].copy_from_slice(&0xf0u16.to_le_bytes());
        payload[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        payload
    }

    struct TempExe(PathBuf);

    impl TempExe {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "lullnudge-updater-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            let exe = Self(dir.join("LullNudge.exe"));
            fs::write(&exe.0, b"OLD_BINARY").unwrap();
            exe
        }
    }

    impl Drop for TempExe {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
            let _ = fs::remove_file(sibling_artifact_path(&self.0, ".new"));
            let _ = fs::remove_file(sibling_artifact_path(&self.0, ".old"));
            let _ = fs::remove_dir(self.0.parent().unwrap());
        }
    }

    #[test]
    fn version_parsing_and_ordering() {
        assert_eq!(
            Version::parse("v1.0.1"),
            Some(Version {
                major: 1,
                minor: 0,
                patch: 1
            })
        );
        assert_eq!(
            Version::parse("1.2"),
            Some(Version {
                major: 1,
                minor: 2,
                patch: 0
            })
        );
        assert_eq!(Version::parse("v1.0.1-beta.1"), None);
        assert_eq!(Version::parse("python-original"), None);
        assert!(Version::parse("v1.0.10").unwrap() > Version::parse("v1.0.2").unwrap());
        assert!(Version::parse("v1.1.0").unwrap() > Version::parse("v1.0.99").unwrap());
    }

    #[test]
    fn sha256_matches_nist_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn parses_github_release_json_with_digest_and_checksum_asset() {
        let json = r#"{
            "tag_name": "v1.2.3",
            "draft": false,
            "prerelease": false,
            "body": "修复了一些问题\n支持\"自动更新\"",
            "assets": [
                {
                    "name": "LullNudge.exe",
                    "digest": "sha256:BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
                    "browser_download_url": "https://github.com/selaky/LullNudge/releases/download/v1.2.3/LullNudge.exe"
                },
                {
                    "name": "LullNudge.exe.sha256",
                    "browser_download_url": "https://github.com/selaky/LullNudge/releases/download/v1.2.3/LullNudge.exe.sha256"
                }
            ]
        }"#;
        let info = parse_latest_release(json, Version::parse("1.2.2").unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(info.version, Version::parse("1.2.3").unwrap());
        assert_eq!(
            info.download_url,
            "https://github.com/selaky/LullNudge/releases/download/v1.2.3/LullNudge.exe"
        );
        assert_eq!(
            info.sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(
            info.checksum_url.as_deref(),
            Some(
                "https://github.com/selaky/LullNudge/releases/download/v1.2.3/LullNudge.exe.sha256"
            )
        );
    }

    #[test]
    fn current_release_does_not_need_download_assets() {
        let json = r#"{"tag_name": "v1.2.3", "assets": []}"#;
        assert_eq!(
            parse_latest_release(json, Version::parse("1.2.3").unwrap()),
            Ok(None)
        );
    }

    #[test]
    fn rejects_missing_or_invalid_sha256_before_download() {
        let mut info = release("9.1.0");
        info.download_url = "https://untrusted.example/LullNudge.exe".into();
        assert_eq!(download_and_stage(&info).unwrap_err(), MISSING_SHA256);
        info.sha256 = Some("not a checksum".into());
        assert_eq!(download_and_stage(&info).unwrap_err(), MISSING_SHA256);
    }

    #[test]
    fn validates_pe64_with_sha256_and_rejects_a_mismatch() {
        let payload = pe64();
        validate_pe_binary(&payload, &sha256_hex(&payload)).unwrap();
        assert_eq!(
            validate_pe_binary(&payload, &"0".repeat(64)).unwrap_err(),
            "更新文件校验不通过，已中止安装"
        );
    }

    #[test]
    fn rejects_invalid_pe64_headers() {
        let valid = pe64();
        for (offset, replacement) in [
            (0, &b"XX"[..]),
            (0x3c, &u32::MAX.to_le_bytes()),
            (0x80, b"PX"),
            (0x84, &0x14cu16.to_le_bytes()),
            (0x94, &0u16.to_le_bytes()),
            (0x98, &0x10bu16.to_le_bytes()),
        ] {
            let mut payload = valid.clone();
            payload[offset..offset + replacement.len()].copy_from_slice(replacement);
            assert_eq!(
                validate_pe_binary(&payload, "").unwrap_err(),
                INVALID_PE64,
                "offset {offset:#x}"
            );
        }
        assert_eq!(validate_pe_binary(b"MZ", "").unwrap_err(), INVALID_PE64);
    }

    #[test]
    fn redirects_resolve_relative_references_and_reject_untrusted_destinations() {
        let base =
            trusted_update_url("https://api.github.com:444/repos/releases/latest?old=1").unwrap();
        for (location, expected) in [
            (
                "../assets/./LullNudge.exe?sig=abc#fragment",
                "/repos/assets/LullNudge.exe?sig=abc",
            ),
            ("/assets/file", "/assets/file"),
            ("?next=1", "/repos/releases/latest?next=1"),
            ("#fragment", "/repos/releases/latest?old=1"),
        ] {
            let next = resolve_redirect(&base, location).unwrap();
            assert_eq!(
                (next.host.as_str(), next.port, next.path_and_query.as_str()),
                (base.host.as_str(), 444, expected)
            );
        }
        let next =
            resolve_redirect(&base, "//RELEASE-ASSETS.GITHUBUSERCONTENT.COM?sig=abc").unwrap();
        assert_eq!(next.host, "release-assets.githubusercontent.com");
        assert_eq!(next.path_and_query, "/?sig=abc");
        for host in [
            "example.com",
            "github.com.example.com",
            "fakegithubusercontent.com",
        ] {
            assert_eq!(
                resolve_redirect(&base, &format!("https://{host}/file")).unwrap_err(),
                format!("更新跳转至不受信任的域名：{host}")
            );
        }
        for invalid in [
            "http://github.com/file",
            "//github.com@example.com/file",
            "https://example.com\\@github.com/file",
        ] {
            assert!(resolve_redirect(&base, invalid).is_err());
        }
        assert!(trusted_update_url("https://example.com/LullNudge.exe").is_err());
    }

    #[test]
    fn redirect_chain_stops_at_limit_and_drops_api_headers_on_host_change() {
        let base = trusted_update_url(LATEST_RELEASE_URL).unwrap();
        let headers = ["X-GitHub-Api-Version: 2022-11-28"];
        let mut requests = 0;
        let result = follow_redirects(base, &headers, |url, actual| {
            requests += 1;
            let location = match requests {
                1 => {
                    assert_eq!(actual, headers);
                    "./next"
                }
                2 => {
                    assert_eq!(actual, headers);
                    "https://objects.githubusercontent.com/file"
                }
                3 => {
                    assert!(actual.is_empty());
                    assert_eq!(url.host, "objects.githubusercontent.com");
                    LATEST_RELEASE_URL
                }
                _ => {
                    assert!(actual.is_empty());
                    "?again"
                }
            };
            Ok(HttpResult::Redirect(location.to_owned()))
        });
        assert_eq!(requests, MAX_REDIRECTS + 1);
        assert_eq!(result.err().unwrap(), "更新跳转次数过多，已取消下载");
    }

    #[test]
    fn staging_preserves_original_until_swap_and_cleanup_removes_backup() {
        let temp = TempExe::new();
        let exe = &temp.0;
        let old = sibling_artifact_path(exe, ".old");
        fs::write(&old, b"STALE_BACKUP").unwrap();
        let new = stage_executable(exe, b"NEW_BINARY").unwrap();
        assert_eq!(new, sibling_artifact_path(exe, ".new"));
        assert_eq!(fs::read(&new).unwrap(), b"NEW_BINARY");
        assert_eq!(fs::read(exe).unwrap(), b"OLD_BINARY");
        assert_eq!(fs::read(&old).unwrap(), b"STALE_BACKUP");
        replace_executable(exe, &new, |from, to| fs::rename(from, to)).unwrap();
        assert_eq!(fs::read(exe).unwrap(), b"NEW_BINARY");
        assert_eq!(fs::read(&old).unwrap(), b"OLD_BINARY");
        assert!(!new.exists());
        cleanup_stale_files(exe);
        assert!(!old.exists());
    }

    #[test]
    fn failed_swap_restores_original() {
        let temp = TempExe::new();
        let exe = &temp.0;
        let new = sibling_artifact_path(exe, ".new");
        let err = replace_executable(exe, &new, |from, to| fs::rename(from, to)).unwrap_err();
        assert!(err.starts_with("替换程序文件失败，已恢复原版本："), "{err}");
        assert_eq!(fs::read(exe).unwrap(), b"OLD_BINARY");
        assert!(!sibling_artifact_path(exe, ".old").exists());
    }

    #[test]
    fn failed_rollback_reports_both_errors_and_preserves_backup_on_retry() {
        let temp = TempExe::new();
        let exe = &temp.0;
        let old = sibling_artifact_path(exe, ".old");
        let new = stage_executable(exe, b"NEW_BINARY").unwrap();
        let err = replace_executable(exe, &new, |from, to| {
            if from == new {
                Err(io::Error::other("swap failed"))
            } else if from == old {
                Err(io::Error::other("rollback failed"))
            } else {
                fs::rename(from, to)
            }
        })
        .unwrap_err();
        assert_eq!(
            err,
            format!(
                "替换程序文件失败（swap failed），且自动恢复失败（rollback failed）。原程序备份在：{}",
                old.display()
            )
        );
        assert_eq!(fs::read(&old).unwrap(), b"OLD_BINARY");
        let new = stage_executable(exe, b"NEW_RETRY").unwrap();
        assert!(replace_executable(exe, &new, |from, to| fs::rename(from, to)).is_err());
        assert_eq!(fs::read(old).unwrap(), b"OLD_BINARY");
    }

    #[test]
    fn worker_coalesces_checks_and_upgrades_manual_flag() {
        let (mut worker, incoming, outgoing) = worker_channels();

        // Background check starts, then manual check upgrades it without sending a second request.
        worker.check(false);
        assert_eq!(worker.state(), &State::Checking { manual: false });
        worker.check(true);
        assert_eq!(worker.state(), &State::Checking { manual: true });
        assert!(matches!(incoming.try_recv().unwrap(), Request::Check));
        assert!(incoming.try_recv().is_err());

        // Silent-then-upgraded manual check receiving NoRelease surfaces NoRelease.
        outgoing
            .send(Completion::Checked(Err(CheckError::NoRelease)))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::Changed);
        assert_eq!(worker.state(), &State::NoRelease);

        // Background check receiving NoRelease stays quietly Idle.
        worker.check(false);
        let _ = incoming.try_recv().unwrap();
        outgoing
            .send(Completion::Checked(Err(CheckError::NoRelease)))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::Changed);
        assert_eq!(worker.state(), &State::Idle);
    }

    #[test]
    fn available_silently_refreshes_assets_and_version_preserves_on_network_failure_and_clears_if_current()
     {
        let (mut worker, incoming, outgoing) = worker_channels();
        let first = release("9.1.0");
        let mut new_asset = first.clone();
        new_asset.download_url.push_str("?asset=2");
        let newer = release("9.1.1");
        let expected = State::Available(newer.clone());
        worker.state = State::Available(first.clone());
        for (before, after) in [(first, new_asset.clone()), (new_asset, newer)] {
            worker.check(false);
            worker.check(false);
            assert_eq!(worker.state(), &State::Available(before));
            assert!(matches!(incoming.try_recv().unwrap(), Request::Check));
            assert!(incoming.try_recv().is_err());
            outgoing
                .send(Completion::Checked(Ok(Some(after.clone()))))
                .unwrap();
            assert_eq!(worker.poll(), PollOutcome::Changed);
            assert_eq!(worker.state(), &State::Available(after));
        }
        worker.check(false);
        let _ = incoming.try_recv().unwrap();
        outgoing
            .send(Completion::Checked(Err(CheckError::Failed(
                "网络中断".into(),
            ))))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::None);
        assert_eq!(worker.state(), &expected);
        worker.check(false);
        let _ = incoming.try_recv().unwrap();
        outgoing.send(Completion::Checked(Ok(None))).unwrap();
        assert_eq!(worker.poll(), PollOutcome::Changed);
        assert_eq!(worker.state(), &State::UpToDate { manual: false });
    }

    #[test]
    fn pending_refresh_does_not_overwrite_install_and_retry_uses_latest_release() {
        let (mut worker, incoming, outgoing) = worker_channels();
        let original = release("9.1.0");
        let latest = release("9.1.1");
        worker.state = State::Available(original.clone());
        worker.check(false);
        assert!(matches!(incoming.try_recv().unwrap(), Request::Check));
        worker.install();
        assert!(matches!(
            incoming.try_recv().unwrap(),
            Request::Install { refresh: false, .. }
        ));
        outgoing
            .send(Completion::Checked(Ok(Some(latest.clone()))))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::None);
        assert_eq!(worker.state(), &State::Updating(original.version));
        outgoing
            .send(Completion::Staged(original.clone(), Err("网络中断".into())))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::Error("网络中断".into()));
        assert_eq!(
            worker.state(),
            &State::UpdateFailed(original, "网络中断".into())
        );

        worker.install();
        let Request::Install {
            release,
            refresh: true,
        } = incoming.try_recv().unwrap()
        else {
            panic!("retry didn't request a metadata refresh");
        };
        let checked = prepare_install(release, true, || Ok(Some(latest.clone())));
        outgoing.send(checked).unwrap();
        assert_eq!(worker.poll(), PollOutcome::Error(MISSING_SHA256.into()));
        assert_eq!(
            worker.state(),
            &State::UpdateFailed(latest.clone(), MISSING_SHA256.into())
        );

        worker.install();
        let _ = incoming.try_recv().unwrap();
        let target = PathBuf::from(r"C:\Apps\LullNudge.exe.new");
        outgoing
            .send(Completion::Staged(latest.clone(), Ok(Some(target.clone()))))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::Restart(target.clone()));
        assert_eq!(worker.state(), &State::ReadyToRestart(latest));
        assert_eq!(worker.poll(), PollOutcome::None);
    }
}
