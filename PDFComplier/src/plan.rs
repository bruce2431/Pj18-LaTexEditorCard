//! Pure TOC prediction and page layout. No file or process operations.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Default, Deserialize)]
pub struct Counters {
    #[serde(default)]
    section: i64,
    #[serde(default)]
    subsection: i64,
    #[serde(default)]
    subsubsection: i64,
}

#[derive(Deserialize)]
pub struct Prediction {
    text: String,
    #[serde(default)]
    counters: Counters,
    chapter_no: i64,
}

#[derive(Deserialize)]
pub struct PlanSpec {
    predictions: Vec<Prediction>,
    book_like: bool,
    max_rank: i32,
    #[serde(default)]
    unnumbered_levels: Vec<String>,
    pages: Vec<u64>,
    openright: Vec<bool>,
    front_pages: u64,
}

#[derive(Serialize)]
pub struct PlanResult {
    ok: bool,
    pub predictions: Vec<Option<String>>,
    pub starts: Vec<u64>,
}

pub(crate) fn commented(text: &str, pos: usize) -> bool {
    let start = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    let bytes = text.as_bytes();
    for i in start..pos {
        if bytes[i] == b'%' {
            let mut j = i;
            while j > start && bytes[j - 1] == b'\\' {
                j -= 1;
            }
            if (i - j) % 2 == 0 {
                return true;
            }
        }
    }
    false
}

fn plain_title(title: &str) -> Option<&str> {
    if title.is_empty()
        || title.trim() != title
        || title.chars().any(|c| "\\{}$%&#_^~\r\n\t".contains(c))
    {
        None
    } else {
        Some(title)
    }
}

fn group_end(text: &str, start: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (offset, ch) in text[start..].char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(start + offset);
            }
        }
    }
    None
}

fn heading_title(text: &str, mut pos: usize) -> Option<&str> {
    while matches!(text.as_bytes().get(pos), Some(b' ' | b'\t')) {
        pos += 1;
    }
    let mut short = None;
    if text.as_bytes().get(pos) == Some(&b'[') {
        let end = group_end(text, pos, '[', ']')?;
        short = Some(&text[pos + 1..end]);
        pos = end + 1;
    }
    while matches!(text.as_bytes().get(pos), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        pos += 1;
    }
    if text.as_bytes().get(pos) != Some(&b'{') {
        return None;
    }
    let end = group_end(text, pos, '{', '}')?;
    plain_title(short.unwrap_or(&text[pos + 1..end]))
}

fn rank(level: &str) -> i32 {
    match level {
        "part" => 0,
        "chapter" => 1,
        "section" => 2,
        "subsection" => 3,
        "subsubsection" => 4,
        _ => 99,
    }
}

fn predict(p: &Prediction, spec: &PlanSpec, unnumbered: &HashSet<&str>) -> Option<String> {
    static HEADINGS: OnceLock<Regex> = OnceLock::new();
    let re = HEADINGS.get_or_init(|| {
        Regex::new(r"\\(part|chapter|section|subsection|subsubsection)\b(\s*\*)?").unwrap()
    });
    let (mut sec, mut sub, mut ssub) = (
        p.counters.section,
        p.counters.subsection,
        p.counters.subsubsection,
    );
    let mut output = String::new();
    for cap in re.captures_iter(&p.text) {
        let full = cap.get(0)?;
        if commented(&p.text, full.start()) || cap.get(2).is_some() {
            continue;
        }
        let level = cap.get(1)?.as_str();
        if matches!(level, "part" | "chapter") {
            return None;
        }
        let title = heading_title(&p.text, full.end())?;
        if rank(level) > spec.max_rank {
            continue;
        }
        if unnumbered.contains(level) {
            return None;
        }
        match level {
            "section" => {
                sec = sec.checked_add(1)?;
                sub = 0;
                ssub = 0;
            }
            "subsection" => {
                sub = sub.checked_add(1)?;
                ssub = 0;
            }
            _ => {
                ssub = ssub.checked_add(1)?;
            }
        }
        let mut num = String::new();
        if spec.book_like {
            num.push_str(&format!("{}.", p.chapter_no));
        }
        num.push_str(&sec.to_string());
        if level != "section" {
            num.push_str(&format!(".{sub}"));
        }
        if level == "subsubsection" {
            num.push_str(&format!(".{ssub}"));
        }
        output.push_str(&format!(
            "\\contentsline {{{level}}}{{\\numberline {{{num}}}{title}}}{{1}}{{{level}.{num}}}%\n"
        ));
    }
    Some(output)
}

pub fn run(spec: &PlanSpec) -> Result<PlanResult, String> {
    if spec.pages.len() != spec.openright.len() {
        return Err("pages and openright lengths differ".into());
    }
    let mut pos = spec.front_pages.checked_add(1).ok_or("page overflow")?;
    let mut starts = Vec::with_capacity(spec.pages.len());
    for (&pages, &openright) in spec.pages.iter().zip(&spec.openright) {
        if openright && pos % 2 == 0 {
            pos = pos.checked_add(1).ok_or("page overflow")?;
        }
        starts.push(pos);
        pos = pos.checked_add(pages).ok_or("page overflow")?;
    }
    let unnumbered = spec.unnumbered_levels.iter().map(String::as_str).collect();
    Ok(PlanResult {
        ok: true,
        predictions: spec
            .predictions
            .iter()
            .map(|p| predict(p, spec, &unnumbered))
            .collect(),
        starts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_unicode_prediction() {
        let spec: PlanSpec = serde_json::from_str(
            r#"{
            "predictions":[{"text":"\\section{中文}\\subsection{短}{长}",
            "chapter_no":2}],"book_like":true,"max_rank":3,
            "pages":[2,3,1],"openright":[true,true,false],"front_pages":1
        }"#,
        )
        .unwrap();
        let result = run(&spec).unwrap();
        assert_eq!(result.starts, vec![3, 5, 8]);
        assert!(result.predictions[0].as_ref().unwrap().contains("中文"));
        assert!(result.predictions[0].as_ref().unwrap().contains("2.1.1"));
    }

    #[test]
    fn rejects_mismatched_layout() {
        let spec: PlanSpec = serde_json::from_str(
            r#"{
            "predictions":[],"book_like":false,"max_rank":3,
            "pages":[1],"openright":[],"front_pages":0
        }"#,
        )
        .unwrap();
        assert!(run(&spec).is_err());
    }
}
