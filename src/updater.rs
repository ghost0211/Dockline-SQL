use eframe::egui::Context;
use serde::Deserialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
};

pub const REPO_OWNER: &str = "ghost0211";
pub const REPO_NAME: &str = "Dockline-SQL";
pub const REPO_URL: &str = "https://github.com/ghost0211/Dockline-SQL";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub tag: String,
    pub title: String,
    pub notes: String,
    pub html_url: String,
    pub installer_name: Option<String>,
    pub installer_url: Option<String>,
    pub installer_size: Option<u64>,
    pub checksums_url: Option<String>,
}

#[derive(Clone, Debug)]
pub enum CheckStatus {
    UpToDate { current: String },
    Available(ReleaseInfo),
}

pub struct DownloadJob {
    pub downloaded: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub cancel: Arc<AtomicBool>,
    pub done: Receiver<Result<PathBuf, String>>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

pub fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_version(remote), parse_version(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn expected_sha256(sums_text: &str, filename: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let first = parts.next()?;
        let rest = parts.next()?;
        let name = rest.trim_start_matches('*');
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if base.eq_ignore_ascii_case(filename)
            && first.len() == 64
            && first.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(first.to_ascii_lowercase());
        }
    }
    None
}

pub fn check_latest_async(ctx: Context) -> Receiver<Result<CheckStatus, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = check_latest();
        let _ = tx.send(result);
        ctx.request_repaint();
    });
    rx
}

pub fn download_installer_async(ctx: Context, release: ReleaseInfo) -> DownloadJob {
    let downloaded = Arc::new(AtomicU64::new(0));
    let total = Arc::new(AtomicU64::new(release.installer_size.unwrap_or(0)));
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, done) = mpsc::channel();

    let dl = Arc::clone(&downloaded);
    let tot = Arc::clone(&total);
    let stop = Arc::clone(&cancel);
    thread::spawn(move || {
        let result = download_and_verify(&release, &dl, &tot, &stop, &ctx);
        let _ = tx.send(result);
        ctx.request_repaint();
    });

    DownloadJob {
        downloaded,
        total,
        cancel,
        done,
    }
}

pub fn launch_installer(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        std::process::Command::new(path)
            .args(["/SILENT", "/CLOSEAPPLICATIONS", "/NORESTART", "/RELAUNCH=1"])
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Failed to launch installer: {err}"))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("In-app installer updates are supported on Windows only.".into())
    }
}

fn check_latest() -> Result<CheckStatus, String> {
    let url = format!("https://api.github.com/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest");
    let body = http_get_bytes(
        &url,
        &[
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ],
        2 * 1024 * 1024,
    )?;
    let release: GithubRelease = serde_json::from_slice(&body)
        .map_err(|err| format!("Invalid GitHub API response: {err}"))?;
    if !is_newer(&release.tag_name, CURRENT_VERSION) {
        return Ok(CheckStatus::UpToDate {
            current: CURRENT_VERSION.to_owned(),
        });
    }
    let installer = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower.ends_with(".exe") && lower.contains("setup")
    });
    let checksums = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower == "sha256sums.txt" || lower.ends_with(".sha256")
    });
    Ok(CheckStatus::Available(ReleaseInfo {
        tag: release.tag_name,
        title: if release.name.trim().is_empty() {
            "New release".into()
        } else {
            release.name
        },
        notes: release.body,
        html_url: release.html_url,
        installer_name: installer.map(|a| a.name.clone()),
        installer_url: installer.map(|a| a.browser_download_url.clone()),
        installer_size: installer.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
    }))
}

fn download_and_verify(
    release: &ReleaseInfo,
    downloaded: &AtomicU64,
    total: &AtomicU64,
    cancel: &AtomicBool,
    ctx: &Context,
) -> Result<PathBuf, String> {
    let url = release
        .installer_url
        .as_deref()
        .ok_or_else(|| "This release does not include a Windows installer package.".to_owned())?;
    let filename = release
        .installer_name
        .as_deref()
        .unwrap_or("Dockline-SQL-Setup.exe");
    let safe_name = filename
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .unwrap_or("Dockline-SQL-Setup.exe");

    let sum_url = release.checksums_url.as_deref().ok_or_else(|| {
        "This release does not publish a SHA256SUMS.txt checksum file; refusing unverified installation."
            .to_owned()
    })?;
    let sum_bytes = http_get_bytes(sum_url, &[], 256 * 1024)
        .map_err(|err| format!("Failed to download SHA-256 checksums: {err}"))?;
    let sum_text = String::from_utf8_lossy(&sum_bytes);
    let expected_hash = expected_sha256(&sum_text, safe_name).ok_or_else(|| {
        format!(
            "SHA-256 checksum entry for {safe_name} was not found in SHA256SUMS.txt; refusing installation."
        )
    })?;

    let dir = std::env::temp_dir().join("DocklineSQL-Update");
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create update folder: {e}"))?;
    let dest = dir.join(safe_name);
    let part = dir.join(format!("{safe_name}.part"));
    let _ = fs::remove_file(&part);

    let actual_hash = http_download_file(url, &part, downloaded, total, cancel, ctx)?;
    if cancel.load(Ordering::Relaxed) {
        let _ = fs::remove_file(&part);
        return Err("Download cancelled.".into());
    }
    if !actual_hash.eq_ignore_ascii_case(&expected_hash) {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "Installer SHA-256 verification failed (expected {expected_hash}, got {actual_hash})."
        ));
    }

    let _ = fs::remove_file(&dest);
    fs::rename(&part, &dest).map_err(|e| format!("Could not finalize downloaded file: {e}"))?;
    Ok(dest)
}

#[cfg(windows)]
fn http_get_bytes(
    url: &str,
    headers: &[(&str, &str)],
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    winhttp_request(url, headers, |chunk, _| {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err("Response exceeded size limit.".into());
        }
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

#[cfg(windows)]
fn http_download_file(
    url: &str,
    dest: &Path,
    downloaded: &AtomicU64,
    total: &AtomicU64,
    cancel: &AtomicBool,
    ctx: &Context,
) -> Result<String, String> {
    let file = fs::File::create(dest).map_err(|e| format!("Could not create temp file: {e}"))?;
    let mut writer = std::io::BufWriter::new(file);
    let mut hasher = Sha256::new();
    let mut written = 0u64;

    winhttp_request(url, &[], |chunk, content_len| {
        if cancel.load(Ordering::Relaxed) {
            return Err("Download cancelled.".into());
        }
        if let Some(len) = content_len
            && len > 0
        {
            total.store(len, Ordering::Relaxed);
        }
        writer
            .write_all(chunk)
            .map_err(|e| format!("Write error: {e}"))?;
        hasher.update(chunk);
        written = written.saturating_add(chunk.len() as u64);
        downloaded.store(written, Ordering::Relaxed);
        ctx.request_repaint();
        Ok(())
    })?;

    writer.flush().map_err(|e| format!("Flush error: {e}"))?;
    Ok(hasher.finish_hex())
}

#[cfg(windows)]
fn winhttp_request(
    url: &str,
    headers: &[(&str, &str)],
    mut on_chunk: impl FnMut(&[u8], Option<u64>) -> Result<(), String>,
) -> Result<(), String> {
    use std::ptr;
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let (secure, host, port, path) = parse_http_url(url)?;
    let agent = wide(&format!("Dockline-SQL/{CURRENT_VERSION}"));
    let session_raw = unsafe {
        let h = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if h.is_null() {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            )
        } else {
            h
        }
    };
    if session_raw.is_null() {
        return Err("Failed to initialize Windows HTTP client.".into());
    }
    let session = Handle(session_raw);
    unsafe {
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 120_000);
    }

    let host_w = wide(&host);
    let conn_raw = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) };
    if conn_raw.is_null() {
        return Err(format!("Could not connect to {host}."));
    }
    let conn = Handle(conn_raw);

    let verb = wide("GET");
    let path_w = wide(&path);
    let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
    let req_raw = unsafe {
        WinHttpOpenRequest(
            conn.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    };
    if req_raw.is_null() {
        return Err("Failed to create HTTP request.".into());
    }
    let req = Handle(req_raw);

    if !headers.is_empty() {
        let mut header_block = String::new();
        for (k, v) in headers {
            header_block.push_str(k);
            header_block.push_str(": ");
            header_block.push_str(v);
            header_block.push_str("\r\n");
        }
        let hw = wide(&header_block);
        unsafe {
            WinHttpAddRequestHeaders(
                req.0,
                hw.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }
    }

    let sent = unsafe {
        WinHttpSendRequest(req.0, ptr::null(), 0, ptr::null(), 0, 0, 0) != 0
            && WinHttpReceiveResponse(req.0, ptr::null_mut()) != 0
    };
    if !sent {
        return Err(
            "Network request failed. Check your internet connection or proxy settings.".into(),
        );
    }

    let mut status: u32 = 0;
    let mut status_len = size_of::<u32>() as u32;
    let ok_status = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&raw mut status).cast(),
            &raw mut status_len,
            ptr::null_mut(),
        ) != 0
    };
    if !ok_status {
        return Err("Could not read HTTP status code.".into());
    }
    if status == 404 {
        return Err("No published GitHub Release was found yet.".into());
    }
    if status == 403 || status == 429 {
        return Err(format!(
            "GitHub API rate limit reached (HTTP {status}). Please try again later."
        ));
    }
    if !(200..300).contains(&status) {
        return Err(format!("Server returned HTTP {status}."));
    }

    let mut cl_buf = [0u16; 32];
    let mut cl_bytes = (cl_buf.len() * size_of::<u16>()) as u32;
    let content_length = unsafe {
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH,
            ptr::null(),
            cl_buf.as_mut_ptr().cast(),
            &raw mut cl_bytes,
            ptr::null_mut(),
        ) != 0
        {
            let chars = (cl_bytes as usize) / size_of::<u16>();
            String::from_utf16_lossy(&cl_buf[..chars])
                .trim_matches('\0')
                .trim()
                .parse::<u64>()
                .ok()
        } else {
            None
        }
    };

    let mut buf = vec![0u8; 32 * 1024];
    let mut total_read = 0u64;
    loop {
        let mut available: u32 = 0;
        let ok = unsafe { WinHttpQueryDataAvailable(req.0, &raw mut available) != 0 };
        if !ok {
            return Err("Failed while reading response stream.".into());
        }
        if available == 0 {
            break;
        }
        let mut remaining = available as usize;
        while remaining > 0 {
            let want = remaining.min(buf.len()) as u32;
            let mut read: u32 = 0;
            let ok = unsafe {
                WinHttpReadData(req.0, buf.as_mut_ptr().cast(), want, &raw mut read) != 0
            };
            if !ok {
                return Err("Failed while downloading data.".into());
            }
            if read == 0 {
                break;
            }
            total_read = total_read.saturating_add(u64::from(read));
            on_chunk(&buf[..read as usize], content_length)?;
            remaining = remaining.saturating_sub(read as usize);
        }
    }
    if let Some(expected_len) = content_length
        && total_read != expected_len
    {
        return Err(format!(
            "Incomplete download: received {total_read} of {expected_len} bytes."
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn http_get_bytes(
    _url: &str,
    _headers: &[(&str, &str)],
    _max_bytes: usize,
) -> Result<Vec<u8>, String> {
    Err("In-app update checks are supported on Windows only.".into())
}

#[cfg(not(windows))]
fn http_download_file(
    _url: &str,
    _dest: &Path,
    _downloaded: &AtomicU64,
    _total: &AtomicU64,
    _cancel: &AtomicBool,
    _ctx: &Context,
) -> Result<String, String> {
    Err("In-app update downloads are supported on Windows only.".into())
}

#[cfg(any(windows, test))]
fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Unsupported URL scheme: {url}"));
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') => (
            h,
            p.parse::<u16>()
                .map_err(|_| format!("Invalid port in URL: {url}"))?,
        ),
        _ => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err(format!("Missing host in URL: {url}"));
    }
    Ok((secure, host.to_owned(), port, path.to_owned()))
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// Pure-Rust FIPS 180-4 SHA-256 implementation for verifying downloaded release installers.
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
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

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (slot, chunk) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (&k, &word) in Self::K.iter().zip(&w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.saturating_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().unwrap();
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finish_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        let pad_zeros = if self.buf_len <= 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        let zeros = [0u8; 64];
        let mut left = pad_zeros;
        while left > 0 {
            let n = left.min(64);
            self.update(&zeros[..n]);
            left -= n;
        }
        self.update(&bit_len.to_be_bytes());
        let mut hex = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(hex, "{word:08x}");
        }
        hex
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_parses_urls_and_computes_sha256() {
        assert!(is_newer("v0.6.1", "0.6.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("v0.6.0", "0.6.0"));
        assert!(!is_newer("v0.5.9", "0.6.0"));

        let (sec, host, port, path) =
            parse_http_url("https://api.github.com/repos/ghost0211/Dockline-SQL/releases/latest")
                .unwrap();
        assert!(sec);
        assert_eq!(host, "api.github.com");
        assert_eq!(port, 443);
        assert_eq!(path, "/repos/ghost0211/Dockline-SQL/releases/latest");

        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            h.finish_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let sums = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  Dockline-SQL-Setup-0.6.0.exe\n";
        assert_eq!(
            expected_sha256(sums, "Dockline-SQL-Setup-0.6.0.exe").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }
}
