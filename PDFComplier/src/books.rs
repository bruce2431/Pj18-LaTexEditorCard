use crate::util::*;
use serde_json::{Value, json};
use std::{fs, path::Path};
pub fn mime(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}
pub fn regular(p: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(p) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !m.is_symlink()
}
fn scan(root: &Path, dir: &Path, list: &mut Vec<Value>) -> u64 {
    let mut texts = vec![];
    let mut images = vec![];
    let mut newest = 0;
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if name.starts_with('.') || !regular(&path) {
            continue;
        }
        if path.is_dir() {
            if !matches!(
                name.as_str(),
                "node_modules" | "__pycache__" | "venv" | "site-packages" | "target"
            ) {
                newest = newest.max(scan(root, &path, list));
            }
        } else if name.to_lowercase().ends_with(".tex") {
            newest = newest.max(ms(&path));
            texts.push(name);
        } else if mime(&name).starts_with("image/") {
            images.push(name);
        }
    }
    if dir != root && !texts.is_empty() {
        texts.sort();
        images.sort();
        let tex = texts
            .iter()
            .find(|s| s.eq_ignore_ascii_case("main.tex"))
            .unwrap_or(&texts[0]);
        let book = path_str(dir.strip_prefix(root).unwrap()).replace('\\', "/");
        let pdf = ms(dir.join("main.pdf"));
        list.push(
            json!({"name":book,"texName":tex,"mtime":ms(dir.join(tex)),"images":images,
            "pdf":{"exists":pdf>0,"fresh":pdf>0&&pdf+1000>=newest,"mtime":pdf}}),
        );
    }
    newest
}
pub fn books(root: &Path) -> Vec<Value> {
    let mut list = vec![];
    scan(root, root, &mut list);
    list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    list
}
pub fn leaf(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with(['.', ' '])
        && !s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !s.chars().any(char::is_control)
}
pub fn create(root: &Path, name: &str) -> Value {
    let name = name.trim();
    if !leaf(name)
        || name.chars().count() > 60
        || re!(r"(?i)^(?:con|prn|aux|nul|com[0-9]|lpt[0-9])(?:\.|$)").is_match(name)
    {
        return json!({"ok":false,"error":"请使用 1 至 60 个字符的有效书稿目录名"});
    }
    let dir = root.join(name);
    let title = name
        .chars()
        .map(|c| {
            if "#%&_{}$^~".contains(c) {
                format!("\\{c}")
            } else {
                c.to_string()
            }
        })
        .collect::<String>();
    let tex = r"\documentclass[UTF8]{ctexart}
\usepackage{amsmath,amssymb,graphicx}
\title{@title@}
\author{}
\date{\today}
\begin{document}
\maketitle

\section{第一节}
在这里开始写。
\end{document}
"
    .replace("@title@", &title);
    match fs::create_dir(&dir).and_then(|_| fs::write(dir.join("main.tex"), tex)) {
        Ok(()) => json!({"ok":true,"name":name}),
        Err(e) => json!({"ok":false,"error":e.to_string()}),
    }
}
