use std::{
    collections::HashMap,
    ffi::OsStr,
    fmt,
    fs::{self, File},
    io::Write,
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
    ReadyToRestart(PathBuf),
    NoRelease,
    CheckFailed(String),
    UpdateFailed(ReleaseInfo, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    None,
    Restart(PathBuf),
    Error(String),
}

#[derive(Debug)]
enum Request {
    Check,
    Install(ReleaseInfo),
}

#[derive(Debug)]
enum Completion {
    Checked(Result<Option<ReleaseInfo>, CheckError>),
    Installed(ReleaseInfo, Result<PathBuf, String>),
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
    check_manual: bool,
}

impl Worker {
    pub fn start(notify: impl Fn() + Send + 'static) -> Self {
        let (requests, incoming) = mpsc::channel::<Request>();
        let (outgoing, completions) = mpsc::channel::<Completion>();
        thread::spawn(move || {
            cleanup_current_exe_artifacts();
            for request in incoming {
                let completion = match request {
                    Request::Check => Completion::Checked(check_latest_release()),
                    Request::Install(info) => {
                        let result = download_and_replace(&info);
                        Completion::Installed(info, result)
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
            check_manual: false,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn check(&mut self, manual: bool) {
        match &self.state {
            State::Updating(_) | State::ReadyToRestart(_) => return,
            State::Checking { .. } => {
                if manual {
                    self.check_manual = true;
                    self.state = State::Checking { manual: true };
                }
                return;
            }
            // Don't discard a known available update on background periodic checks.
            State::Available(_) if !manual => return,
            _ => (),
        }
        self.check_manual = manual;
        self.state = State::Checking { manual };
        let _ = self.requests.send(Request::Check);
    }

    pub fn install(&mut self) {
        let info = match &self.state {
            State::Available(info) | State::UpdateFailed(info, _) => info.clone(),
            _ => return,
        };
        let version = info.version;
        self.state = State::Updating(version);
        let _ = self.requests.send(Request::Install(info));
    }

    pub fn poll(&mut self) -> PollOutcome {
        let mut outcome = PollOutcome::None;
        while let Ok(completion) = self.completions.try_recv() {
            match completion {
                Completion::Checked(result) => {
                    let manual = self.check_manual;
                    self.check_manual = false;
                    match result {
                        Ok(Some(release)) => self.state = State::Available(release),
                        Ok(None) => self.state = State::UpToDate { manual },
                        Err(CheckError::NoRelease) => {
                            self.state = if manual {
                                State::NoRelease
                            } else {
                                State::Idle
                            };
                        }
                        Err(CheckError::Failed(msg)) => {
                            self.state = if manual {
                                State::CheckFailed(msg)
                            } else {
                                State::Idle
                            };
                        }
                    }
                }
                Completion::Installed(info, result) => match result {
                    Ok(exe_path) => {
                        self.state = State::ReadyToRestart(exe_path.clone());
                        outcome = PollOutcome::Restart(exe_path);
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

fn cleanup_current_exe_artifacts() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_stale_files(&exe);
    }
}

fn sibling_artifact_path(exe_path: &Path, suffix: &str) -> PathBuf {
    let mut name = exe_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "LullNudge.exe".into());
    name.push(suffix);
    exe_path.with_file_name(name)
}

pub fn cleanup_stale_files(exe_path: &Path) {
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
            let release = parse_latest_release(&text).map_err(CheckError::Failed)?;
            if release.version > Version::current() {
                Ok(Some(release))
            } else {
                Ok(None)
            }
        }
        404 => Err(CheckError::NoRelease),
        403 | 429 => Err(CheckError::Failed("GitHub 请求频率受限，请稍后再试".into())),
        code => Err(CheckError::Failed(format!("服务器返回 HTTP {code}"))),
    }
}

fn download_and_replace(info: &ReleaseInfo) -> Result<PathBuf, String> {
    let expected_sha = match (&info.sha256, &info.checksum_url) {
        (Some(hash), _) => Some(hash.clone()),
        (None, Some(url)) => {
            let resp = http_get(url, &[], MAX_CHECKSUM_BYTES, 15_000)?;
            if resp.status != 200 {
                return Err(format!("下载校验文件失败（HTTP {}）", resp.status));
            }
            let text = String::from_utf8(resp.body)
                .map_err(|_| "校验文件格式无效".to_owned())?;
            Some(
                parse_sha256_text(&text)
                    .ok_or_else(|| "无法解析更新包的 SHA-256 校验值".to_owned())?,
            )
        }
        (None, None) => None,
    };

    let resp = http_get(&info.download_url, &[], MAX_BINARY_BYTES, 60_000)?;
    if resp.status != 200 {
        return Err(format!("下载更新包失败（HTTP {}）", resp.status));
    }
    validate_pe_binary(&resp.body, expected_sha.as_deref())?;

    let exe_path = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径：{e}"))?;
    stage_and_swap_executable(&exe_path, &resp.body)?;
    Ok(exe_path)
}

fn validate_pe_binary(bytes: &[u8], expected_sha256: Option<&str>) -> Result<(), String> {
    if bytes.len() < MIN_BINARY_BYTES || !bytes.starts_with(b"MZ") {
        return Err("下载的更新文件不完整或格式无效".into());
    }
    if let Some(expected) = expected_sha256 {
        let actual = sha256_hex(bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err("更新文件校验不通过，已中止安装".into());
        }
    }
    Ok(())
}

fn stage_and_swap_executable(exe_path: &Path, new_bytes: &[u8]) -> Result<(), String> {
    let new_path = sibling_artifact_path(exe_path, ".new");
    let old_path = sibling_artifact_path(exe_path, ".old");

    {
        let mut file = File::create(&new_path)
            .map_err(|e| format!("无法写入更新临时文件（{}）：{e}", new_path.display()))?;
        file.write_all(new_bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| {
                let _ = fs::remove_file(&new_path);
                format!("保存更新临时文件失败：{e}")
            })?;
    }

    if let Err(err) = fs::remove_file(&old_path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        let _ = fs::remove_file(&new_path);
        return Err(format!("无法清理旧版残留文件：{err}"));
    }

    if let Err(err) = fs::rename(exe_path, &old_path) {
        let _ = fs::remove_file(&new_path);
        return Err(format!("无法替换当前程序文件：{err}"));
    }

    if let Err(err) = fs::rename(&new_path, exe_path) {
        let _ = fs::rename(&old_path, exe_path);
        let _ = fs::remove_file(&new_path);
        return Err(format!("写入新版程序失败，已自动恢复原版本：{err}"));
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

#[derive(Debug, PartialEq, Eq)]
struct HttpsUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_https_url(raw: &str) -> Result<HttpsUrl, String> {
    let rest = raw
        .trim()
        .strip_prefix("https://")
        .ok_or_else(|| "仅支持 HTTPS 更新地址".to_owned())?;
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("更新地址格式无效".into());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => {
            let port = p
                .parse::<u16>()
                .map_err(|_| "更新地址端口无效".to_owned())?;
            (h, port)
        }
        None => (authority, 443),
    };
    if !is_allowed_github_host(host) {
        return Err(format!("拒绝访问不受信任的更新域名：{host}"));
    }
    Ok(HttpsUrl {
        host: host.to_owned(),
        port,
        path_and_query: path_and_query.to_owned(),
    })
}

fn is_allowed_github_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == "github.com"
        || host == "api.github.com"
        || host.ends_with(".github.com")
        || host.ends_with(".githubusercontent.com")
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
    let parsed = parse_https_url(url)?;
    let agent = wide(format!("LullNudge/{CURRENT_VERSION}"));
    let host_w = wide(&parsed.host);
    let path_w = wide(&parsed.path_and_query);
    let verb_w = wide("GET");

    unsafe {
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
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, receive_timeout_ms);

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

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&redirect_policy as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );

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

        Ok(HttpResponse { status, body })
    }
}

// ---------------------------------------------------------------------------
// Release JSON parsing
// ---------------------------------------------------------------------------

fn parse_latest_release(text: &str) -> Result<ReleaseInfo, String> {
    let root = parse_json(text)?;
    let obj = root
        .as_object()
        .ok_or_else(|| "GitHub 响应不是有效的 JSON 对象".to_owned())?;
    let tag = obj
        .get("tag_name")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "发布信息中缺少 tag_name".to_owned())?;
    let version =
        Version::parse(tag).ok_or_else(|| format!("无法识别版本号标签：{tag}"))?;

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
            parse_https_url(url)?;
            download_url = Some(url.to_owned());
            if let Some(digest) = asset_obj.get("digest").and_then(JsonValue::as_str) {
                sha256 = parse_sha256_text(digest);
            }
        } else if name.eq_ignore_ascii_case(CHECKSUM_ASSET_NAME) {
            parse_https_url(url)?;
            checksum_url = Some(url.to_owned());
        }
    }

    let download_url =
        download_url.ok_or_else(|| format!("版本 v{version} 尚未上传 {ASSET_NAME}"))?;

    Ok(ReleaseInfo {
        version,
        download_url,
        sha256,
        checksum_url,
    })
}

fn parse_sha256_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let candidate = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed);
    let token = candidate.split_whitespace().next()?;
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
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
        let info = parse_latest_release(json).unwrap();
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
    fn rejects_untrusted_or_non_https_download_urls() {
        assert!(parse_https_url("http://github.com/selaky/LullNudge").is_err());
        assert!(parse_https_url("https://evil.example.com/LullNudge.exe").is_err());
        assert!(parse_https_url("https://objects.githubusercontent.com/file").is_ok());
        assert!(parse_https_url("https://api.github.com/repos/selaky/LullNudge/releases/latest").is_ok());
    }

    #[test]
    fn stage_and_swap_replaces_binary_and_cleanup_removes_old() {
        let dir = std::env::temp_dir().join(format!(
            "lullnudge-updater-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("LullNudge.exe");
        fs::write(&exe, b"OLD_BINARY").unwrap();

        let mut payload = vec![0u8; MIN_BINARY_BYTES];
        payload[0] = b'M';
        payload[1] = b'Z';
        payload[2] = 42;
        let hash = sha256_hex(&payload);
        validate_pe_binary(&payload, Some(&hash)).unwrap();
        assert!(validate_pe_binary(&payload, Some(&"0".repeat(64))).is_err());

        stage_and_swap_executable(&exe, &payload).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), payload);
        assert_eq!(
            fs::read(sibling_artifact_path(&exe, ".old")).unwrap(),
            b"OLD_BINARY"
        );
        assert!(!sibling_artifact_path(&exe, ".new").exists());

        cleanup_stale_files(&exe);
        assert!(!sibling_artifact_path(&exe, ".old").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn worker_coalesces_checks_upgrades_manual_flag_and_retries_failed_install() {
        let (requests, incoming) = mpsc::channel();
        let (outgoing, completions) = mpsc::channel();
        let mut worker = Worker {
            state: State::Idle,
            requests,
            completions,
            check_manual: false,
        };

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
        assert_eq!(worker.poll(), PollOutcome::None);
        assert_eq!(worker.state(), &State::NoRelease);

        // Background check receiving NoRelease stays quietly Idle.
        worker.check(false);
        let _ = incoming.try_recv().unwrap();
        outgoing
            .send(Completion::Checked(Err(CheckError::NoRelease)))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::None);
        assert_eq!(worker.state(), &State::Idle);

        // Discovering a release transitions to Available; background check does not clobber it.
        let release = ReleaseInfo {
            version: Version::parse("1.0.1").unwrap(),
            download_url: "https://github.com/selaky/LullNudge/releases/download/v1.0.1/LullNudge.exe".into(),
            sha256: None,
            checksum_url: None,
        };
        worker.check(false);
        let _ = incoming.try_recv().unwrap();
        outgoing
            .send(Completion::Checked(Ok(Some(release.clone()))))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::None);
        assert_eq!(worker.state(), &State::Available(release.clone()));
        worker.check(false);
        assert!(incoming.try_recv().is_err());

        // Install failure preserves ReleaseInfo so user can click again to retry.
        worker.install();
        assert!(matches!(incoming.try_recv().unwrap(), Request::Install(_)));
        outgoing
            .send(Completion::Installed(release.clone(), Err("网络中断".into())))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::Error("网络中断".into()));
        assert_eq!(
            worker.state(),
            &State::UpdateFailed(release.clone(), "网络中断".into())
        );

        // Retry succeeds and requests restart.
        worker.install();
        assert!(matches!(incoming.try_recv().unwrap(), Request::Install(_)));
        let target = PathBuf::from(r"C:\Apps\LullNudge.exe");
        outgoing
            .send(Completion::Installed(release, Ok(target.clone())))
            .unwrap();
        assert_eq!(worker.poll(), PollOutcome::Restart(target.clone()));
        assert_eq!(worker.state(), &State::ReadyToRestart(target));
    }
}
