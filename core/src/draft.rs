use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::selection::{Selection, SelectionSet};

const MAGIC: &[u8; 4] = b"QDRF";
const FORMAT_VERSION: u16 = 1;

#[derive(Debug, Clone)]
pub struct DraftSnapshot {
    pub mode: u8,
    pub selections: SelectionSet,
    pub text: String,
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".tmp");
    PathBuf::from(name)
}

pub fn encode(snapshot: &DraftSnapshot) -> Vec<u8> {
    let text_bytes = snapshot.text.as_bytes();
    let count = snapshot.selections.ranges.len().min(u32::MAX as usize) as u32;
    let primary = snapshot.selections.primary.min(count.saturating_sub(1) as usize) as u32;

    let mut payload = Vec::with_capacity(1 + 4 + 4 + count as usize * 16 + 4 + text_bytes.len());
    payload.push(snapshot.mode);
    payload.extend_from_slice(&primary.to_le_bytes());
    payload.extend_from_slice(&count.to_le_bytes());
    for sel in snapshot.selections.ranges.iter().take(count as usize) {
        payload.extend_from_slice(&(sel.anchor as u64).to_le_bytes());
        payload.extend_from_slice(&(sel.head as u64).to_le_bytes());
    }
    payload.extend_from_slice(&(text_bytes.len() as u32).to_le_bytes());
    payload.extend_from_slice(text_bytes);

    let crc = crc32fast::hash(&payload);
    let mut frame = Vec::with_capacity(12 + payload.len());
    frame.extend_from_slice(MAGIC);
    frame.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    frame.extend_from_slice(&0u16.to_le_bytes()); // flags
    frame.extend_from_slice(&crc.to_le_bytes());
    frame.extend_from_slice(&payload);
    frame
}

pub fn decode(data: &[u8]) -> Option<DraftSnapshot> {
    if data.len() < 12 + 9 {
        return None;
    }
    if &data[0..4] != MAGIC {
        return None;
    }
    let version = u16::from_le_bytes([data[4], data[5]]);
    if version != FORMAT_VERSION {
        return None;
    }
    let expected_crc = u32::from_le_bytes([data[8], data[9], data[10], data[11]]);
    let payload = &data[12..];
    if crc32fast::hash(payload) != expected_crc {
        return None;
    }
    let mut pos = 0usize;
    let mode = *payload.get(pos)?;
    pos += 1;
    let primary = u32::from_le_bytes(payload.get(pos..pos + 4)?.try_into().ok()?) as usize;
    pos += 4;
    let count = u32::from_le_bytes(payload.get(pos..pos + 4)?.try_into().ok()?) as usize;
    pos += 4;
    if count == 0 || count > 100_000 {
        return None;
    }
    let mut ranges = Vec::with_capacity(count);
    for _ in 0..count {
        let anchor = u64::from_le_bytes(payload.get(pos..pos + 8)?.try_into().ok()?) as usize;
        pos += 8;
        let head = u64::from_le_bytes(payload.get(pos..pos + 8)?.try_into().ok()?) as usize;
        pos += 8;
        ranges.push(Selection::new(anchor, head));
    }
    let text_len = u32::from_le_bytes(payload.get(pos..pos + 4)?.try_into().ok()?) as usize;
    pos += 4;
    let text_bytes = payload.get(pos..pos + text_len)?;
    let text = std::str::from_utf8(text_bytes).ok()?.to_string();
    Some(DraftSnapshot {
        mode,
        selections: SelectionSet::from_ranges(ranges, primary),
        text,
    })
}

pub fn save_atomic(path: &Path, snapshot: &DraftSnapshot) -> std::io::Result<()> {
    if snapshot.text.is_empty() {
        return secure_delete(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_path(path);
    let data = encode(snapshot);
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    file.write_all(&data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load_if_valid(path: &Path) -> Option<DraftSnapshot> {
    let data = fs::read(path).ok()?;
    let snap = decode(&data)?;
    if snap.text.is_empty() {
        None
    } else {
        Some(snap)
    }
}

/// Overwrites the draft with zeros before unlinking (best-effort wipe on clean exit).
pub fn secure_delete(path: &Path) -> std::io::Result<()> {
    let tmp = temp_path(path);
    let _ = fs::remove_file(&tmp);
    if !path.exists() {
        return Ok(());
    }
    if let Ok(meta) = fs::metadata(path) {
        let len = meta.len().min(32 * 1024 * 1024) as usize;
        if let Ok(mut f) = OpenOptions::new().write(true).open(path) {
            let zeros = vec![0u8; 4096];
            let mut left = len;
            while left > 0 {
                let n = left.min(zeros.len());
                if f.write_all(&zeros[..n]).is_err() {
                    break;
                }
                left -= n;
            }
            let _ = f.sync_all();
        }
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
