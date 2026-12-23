use md5::{Digest, Md5};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn hash(data: impl AsRef<[u8]>) -> String {
    Md5::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
pub fn read(p: impl AsRef<Path>) -> String {
    fs::read(p)
        .map(|v| String::from_utf8_lossy(&v).replace("\r\n", "\n"))
        .unwrap_or_default()
}
pub fn json(p: impl AsRef<Path>) -> Value {
    fs::read(p)
        .ok()
        .and_then(|v| serde_json::from_slice(&v).ok())
        .unwrap_or_default()
}
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
        / 1000.
}
pub fn ns(p: impl AsRef<Path>) -> u64 {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}
pub fn ms(p: impl AsRef<Path>) -> u64 {
    ns(p) / 1_000_000
}
pub fn size(p: impl AsRef<Path>) -> u64 {
    fs::metadata(p).map_or(0, |m| m.len())
}
pub fn atom(p: impl AsRef<Path>, data: impl AsRef<[u8]>) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let p = p.as_ref();
    let tmp = p.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let result = fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, p));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn out(dir: &Path, id: &str) -> PathBuf {
    dir.join(".build/floria/out").join(id)
}
pub fn tail(s: &str, n: usize) -> &str {
    &s[s.char_indices()
        .rev()
        .nth(n)
        .map_or(0, |(i, c)| i + c.len_utf8())..]
}
pub fn seconds(t: std::time::Instant) -> f64 {
    t.elapsed().as_millis() as f64 / 1000.
}
pub fn number(v: &Value) -> usize {
    v.as_u64().unwrap_or(0) as usize
}
