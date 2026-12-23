//! Update checking helpers: SemVer comparison, GitHub Releases JSON parsing,
//! trusted URL validation, platform asset matching, and SHA-256 verification.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const GITHUB_REPO: &str = "lwiles692/QuillDock";
pub const LATEST_RELEASE_API_URL: &str =
    "https://api.github.com/repos/lwiles692/QuillDock/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/lwiles692/QuillDock/releases";
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

const MAX_JSON_DEPTH: usize = 64;
const HASH_READ_BUF_SIZE: usize = 64 * 1024;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateTarget {
    MacArm64 = 0,
    MacX64 = 1,
    WindowsX64 = 2,
    WindowsArm64 = 3,
}

impl UpdateTarget {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::MacArm64),
            1 => Some(Self::MacX64),
            2 => Some(Self::WindowsX64),
            3 => Some(Self::WindowsArm64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        if without_v.is_empty() {
            return None;
        }
        // Strip +build metadata per SemVer 2.0.0.
        let before_build = without_v.split('+').next().unwrap_or(without_v);
        if before_build.is_empty() {
            return None;
        }
        let (core, pre) = match before_build.split_once('-') {
            Some((c, p)) => {
                if p.is_empty() {
                    return None;
                }
                for ident in p.split('.') {
                    if ident.is_empty()
                        || !ident
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        return None;
                    }
                }
                (c, Some(p.to_string()))
            }
            None => (before_build, None),
        };

        let mut parts = core.split('.');
        let major_str = parts.next()?;
        let minor_str = parts.next()?;
        let patch_str = parts.next();
        if parts.next().is_some() {
            return None;
        }

        let major = parse_non_empty_u64(major_str)?;
        let minor = parse_non_empty_u64(minor_str)?;
        let patch = match patch_str {
            Some(s) => parse_non_empty_u64(s)?,
            None => 0,
        };

        Some(Self {
            major,
            minor,
            patch,
            prerelease: pre,
        })
    }
}

fn parse_non_empty_u64(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn cmp_prerelease_ident(a: &str, b: &str) -> Ordering {
    let a_num = !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit());
    let b_num = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());
    match (a_num, b_num) {
        (true, true) => match (a.parse::<u128>(), b.parse::<u128>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => {
                let ta = a.trim_start_matches('0');
                let tb = b.trim_start_matches('0');
                ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb))
            }
        },
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => {
                    let mut ia = a.split('.');
                    let mut ib = b.split('.');
                    loop {
                        match (ia.next(), ib.next()) {
                            (Some(xa), Some(xb)) => {
                                let ord = cmp_prerelease_ident(xa, xb);
                                if ord != Ordering::Equal {
                                    return ord;
                                }
                            }
                            (None, Some(_)) => return Ordering::Less,
                            (Some(_), None) => return Ordering::Greater,
                            (None, None) => return Ordering::Equal,
                        }
                    }
                }
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (SemVer::parse(current), SemVer::parse(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub release_name: String,
    pub notes: String,
    pub html_url: String,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub asset_size: u64,
    pub checksums_url: Option<String>,
    pub is_installer: bool,
}

/// Ensures download URLs use HTTPS, have no credentials or custom port, and
/// target official GitHub or GitHub CDN hosts.
pub fn is_trusted_download_url(url: &str) -> bool {
    if url.is_empty()
        || url
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7F || b == b'\\')
    {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains(':') {
        return false;
    }
    let host = authority.to_ascii_lowercase();
    if host == "github.com" || host == "api.github.com" {
        return true;
    }
    if let Some(sub) = host.strip_suffix(".githubusercontent.com") {
        if sub.is_empty() {
            return false;
        }
        return sub.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    }
    false
}

/// Ensures release page URLs stay within the official QuillDock GitHub repository.
pub fn is_trusted_release_page_url(url: &str) -> bool {
    if url.is_empty()
        || url
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7F || b == b'\\')
    {
        return false;
    }
    let prefix = "https://github.com/lwiles692/QuillDock";
    let Some(rest) = url.strip_prefix(prefix) else {
        return false;
    };
    rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#')
}

/// Validates a downloaded installer filename so it cannot escape the cache folder,
/// avoids Windows illegal/reserved names, and only permits `.dmg` or `.exe` files.
pub fn sanitize_asset_filename(name: &str) -> Option<String> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.ends_with(' ')
        || name.ends_with('.')
        || name.bytes().any(|b| {
            b < 0x20
                || b == 0x7F
                || matches!(b, b'<' | b'>' | b':' | b'"' | b'|' | b'?' | b'*')
        })
    {
        return None;
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".dmg") || lower.ends_with(".exe") {
        Some(name.to_string())
    } else {
        None
    }
}

pub fn should_auto_check(last_check_epoch_secs: u64, now_epoch_secs: u64) -> bool {
    if last_check_epoch_secs == 0 {
        return true;
    }
    now_epoch_secs >= last_check_epoch_secs
        && (now_epoch_secs - last_check_epoch_secs) >= CHECK_INTERVAL_SECS
}

pub fn summarize_release_notes(notes: &str, max_chars: usize) -> String {
    let normalized = notes.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = trimmed.chars();
    let count = chars.clone().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = chars.by_ref().take(keep).collect();
    let out_trimmed = out.trim_end().len();
    out.truncate(out_trimmed);
    out.push('…');
    out
}

#[derive(Debug, Clone)]
struct AssetCandidate {
    name: String,
    url: String,
    size: u64,
}

fn select_asset(assets: &[AssetCandidate], target: UpdateTarget) -> Option<(AssetCandidate, bool)> {
    let mut best: Option<(u8, &AssetCandidate, bool)> = None;

    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        let rank: Option<(u8, bool)> = match target {
            UpdateTarget::MacArm64 => {
                if !lower.ends_with(".dmg") {
                    None
                } else if lower.contains("macos") && lower.contains("arm64") {
                    Some((1, true))
                } else if lower.contains("macos") && lower.contains("universal") {
                    Some((2, true))
                } else if !lower.contains("x64")
                    && !lower.contains("x86_64")
                    && !lower.contains("intel")
                {
                    Some((3, true))
                } else {
                    None
                }
            }
            UpdateTarget::MacX64 => {
                if !lower.ends_with(".dmg") {
                    None
                } else if lower.contains("macos")
                    && (lower.contains("x64") || lower.contains("x86_64"))
                {
                    Some((1, true))
                } else if lower.contains("macos") && lower.contains("universal") {
                    Some((2, true))
                } else {
                    None
                }
            }
            UpdateTarget::WindowsX64 => {
                if !lower.ends_with(".exe") {
                    None
                } else if lower.contains("windows")
                    && lower.contains("x64")
                    && lower.contains("setup")
                {
                    Some((1, true))
                } else if lower.contains("x64") && !lower.contains("setup") {
                    Some((2, false))
                } else {
                    None
                }
            }
            UpdateTarget::WindowsArm64 => {
                if !lower.ends_with(".exe") {
                    None
                } else if lower.contains("windows")
                    && lower.contains("arm64")
                    && lower.contains("setup")
                {
                    Some((1, true))
                } else if lower.contains("arm64") && !lower.contains("setup") {
                    Some((2, false))
                } else {
                    None
                }
            }
        };

        if let Some((priority, is_installer)) = rank {
            if sanitize_asset_filename(&asset.name).is_none() {
                continue;
            }
            if best.is_none_or(|(best_p, _, _)| priority < best_p) {
                best = Some((priority, asset, is_installer));
            }
        }
    }

    best.map(|(_, a, is_installer)| (a.clone(), is_installer))
}

pub fn parse_github_release(json: &str, target: UpdateTarget) -> Result<ReleaseInfo, String> {
    let root = JsonParser::new(json).parse()?;
    let obj = match root {
        JsonValue::Object(map) => map,
        _ => return Err("发布信息格式无效（根节点不是对象）".to_string()),
    };

    if obj.get("draft").and_then(JsonValue::as_bool).unwrap_or(false) {
        return Err("最新条目为草稿，已跳过".to_string());
    }
    if obj
        .get("prerelease")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false)
    {
        return Err("最新条目为预发布版本，已跳过".to_string());
    }

    let tag_name = obj
        .get("tag_name")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "发布信息缺少 tag_name".to_string())?
        .to_string();

    if SemVer::parse(&tag_name).is_none() {
        return Err(format!("无法解析版本号：{tag_name}"));
    }

    let version = tag_name
        .strip_prefix('v')
        .or_else(|| tag_name.strip_prefix('V'))
        .unwrap_or(&tag_name)
        .to_string();

    let release_name = obj
        .get("name")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&tag_name)
        .to_string();

    let notes = obj
        .get("body")
        .and_then(JsonValue::as_str)
        .map(|s| s.replace("\r\n", "\n").replace('\r', "\n").trim().to_string())
        .unwrap_or_default();

    let html_url = obj
        .get("html_url")
        .and_then(JsonValue::as_str)
        .filter(|u| is_trusted_release_page_url(u))
        .unwrap_or(RELEASES_PAGE_URL)
        .to_string();

    let mut assets = Vec::new();
    let mut checksums_url: Option<String> = None;

    if let Some(JsonValue::Array(items)) = obj.get("assets") {
        for item in items {
            let Some(map) = item.as_object() else {
                continue;
            };
            let Some(name) = map.get("name").and_then(JsonValue::as_str) else {
                continue;
            };
            let Some(url) = map
                .get("browser_download_url")
                .and_then(JsonValue::as_str)
            else {
                continue;
            };
            if !is_trusted_download_url(url) {
                continue;
            }
            if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
                checksums_url = Some(url.to_string());
                continue;
            }
            let size = map.get("size").and_then(JsonValue::as_u64).unwrap_or(0);
            assets.push(AssetCandidate {
                name: name.to_string(),
                url: url.to_string(),
                size,
            });
        }
    }

    let (asset_name, asset_url, asset_size, is_installer) = match select_asset(&assets, target) {
        Some((cand, installer)) => (Some(cand.name), Some(cand.url), cand.size, installer),
        None => (None, None, 0, false),
    };

    Ok(ReleaseInfo {
        tag_name,
        version,
        release_name,
        notes,
        html_url,
        asset_name,
        asset_url,
        asset_size,
        checksums_url,
        is_installer,
    })
}

/// Parses a `SHA256SUMS.txt` file and returns the lowercase hex digest for `filename`.
pub fn parse_sha256sums(content: &str, filename: &str) -> Option<String> {
    let target_name = filename.trim();
    if target_name.is_empty() {
        return None;
    }
    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(split_idx) = line.find([' ', '\t']) else {
            continue;
        };
        let hash_part = &line[..split_idx];
        if hash_part.len() != 64 || !hash_part.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let mut rest = line[split_idx..].trim_start();
        if let Some(stripped) = rest.strip_prefix('*') {
            rest = stripped;
        }
        if let Some(stripped) = rest.strip_prefix("./") {
            rest = stripped;
        }
        if rest == target_name {
            return Some(hash_part.to_ascii_lowercase());
        }
    }
    None
}

pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<bool, String> {
    let expected = expected_hex.trim();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("预期的 SHA-256 校验值格式无效".to_string());
    }
    let actual = sha256_file(path).map_err(|e| format!("读取安装包失败：{e}"))?;
    let expected_lower = expected.to_ascii_lowercase();
    Ok(constant_time_eq(actual.as_bytes(), expected_lower.as_bytes()))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_encode(&hasher.finalize())
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_READ_BUF_SIZE];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

fn hex_encode(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// Pure-Rust FIPS 180-4 SHA-256 implementation (zero external dependencies).
pub struct Sha256 {
    state: [u32; 8],
    bit_len: u64,
    buffer: [u8; 64],
    buf_len: usize,
}

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            bit_len: 0,
            buffer: [0u8; 64],
            buf_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.bit_len = self.bit_len.wrapping_add((data.len() as u64) << 3);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            if data.len() < need {
                self.buffer[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
                self.buf_len += data.len();
                return;
            }
            self.buffer[self.buf_len..64].copy_from_slice(&data[..need]);
            let block = self.buffer;
            self.compress(&block);
            self.buf_len = 0;
            data = &data[need..];
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.bit_len;
        self.buffer[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buffer[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buffer;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buffer[self.buf_len..56] {
            *b = 0;
        }
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            *slot = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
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

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K256[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

// --- Minimal RFC 8259 JSON reader for GitHub Release payloads ---

#[derive(Debug)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(Option<u64>),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(u) => *u,
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn parse(mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let value = self.parse_value(0)?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err("JSON 末尾存在多余内容".to_string());
        }
        Ok(value)
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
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
        if depth > MAX_JSON_DEPTH {
            return Err("JSON 嵌套层级过深".to_string());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => {
                self.expect_bytes(b"true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.expect_bytes(b"false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.expect_bytes(b"null")?;
                Ok(JsonValue::Null)
            }
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(_) => Err("JSON 格式错误".to_string()),
            None => Err("JSON 内容意外结束".to_string()),
        }
    }

    fn expect_bytes(&mut self, literal: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + literal.len()) == Some(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err("JSON 字面量无效".to_string())
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err("JSON 对象键名必须是字符串".to_string());
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err("JSON 对象缺少冒号".to_string());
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
                _ => return Err("JSON 对象缺少逗号或右花括号".to_string()),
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
            let value = self.parse_value(depth)?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => return Err("JSON 数组缺少逗号或右方括号".to_string()),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "JSON Unicode 转义不完整".to_string())?;
        let mut val = 0u16;
        for &b in slice {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err("JSON Unicode 转义无效".to_string()),
            };
            val = (val << 4) | d;
        }
        self.pos += 4;
        Ok(val)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // '"'
        let mut out = String::new();
        let mut chunk_start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                if self.pos > chunk_start {
                    let s = std::str::from_utf8(&self.bytes[chunk_start..self.pos])
                        .map_err(|_| "JSON 包含无效 UTF-8".to_string())?;
                    out.push_str(s);
                }
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos > chunk_start {
                    let s = std::str::from_utf8(&self.bytes[chunk_start..self.pos])
                        .map_err(|_| "JSON 包含无效 UTF-8".to_string())?;
                    out.push_str(s);
                }
                self.pos += 1;
                let esc = self
                    .peek()
                    .ok_or_else(|| "JSON 转义序列意外结束".to_string())?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0C'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err("JSON 缺少低位代理转义".to_string());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("JSON 低位代理转义无效".to_string());
                            }
                            let combined = 0x10000
                                + (((code - 0xD800) as u32) << 10)
                                + ((low - 0xDC00) as u32);
                            let ch = char::from_u32(combined)
                                .ok_or_else(|| "JSON 代理对码点无效".to_string())?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err("JSON 孤立的低位代理转义".to_string());
                        } else {
                            let ch = char::from_u32(code as u32)
                                .ok_or_else(|| "JSON Unicode 码点无效".to_string())?;
                            out.push(ch);
                        }
                    }
                    _ => return Err("JSON 存在不支持的转义字符".to_string()),
                }
                chunk_start = self.pos;
            } else if b < 0x20 {
                return Err("JSON 字符串包含非法控制字符".to_string());
            } else {
                self.pos += 1;
            }
        }
        Err("JSON 字符串缺少结束引号".to_string())
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        let is_neg = self.peek() == Some(b'-');
        if is_neg {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err("JSON 数字格式无效".to_string()),
        }
        let mut is_int = !is_neg;
        if self.peek() == Some(b'.') {
            is_int = false;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err("JSON 小数部分缺失".to_string());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_int = false;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err("JSON 指数部分缺失".to_string());
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "JSON 数字编码无效".to_string())?;
        let u = if is_int { raw.parse::<u64>().ok() } else { None };
        let _ = raw
            .parse::<f64>()
            .map_err(|_| "JSON 数字超出范围".to_string())?;
        Ok(JsonValue::Number(u))
    }
}
