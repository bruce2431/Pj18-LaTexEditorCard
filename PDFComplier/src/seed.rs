//! Optional start-page hints for a book that still has a PDF but lost its chunk cache.
use crate::document::Doc;
use flate2::read::GzDecoder;
use std::{collections::HashMap, fs::File, io::Read, path::Path};

fn from_sync(data: &str, d: &Doc) -> Option<Vec<usize>> {
    let mut tag = 0;
    let mut page = 0usize;
    let mut hits = vec![HashMap::<usize, usize>::new(); d.chunks.len()];
    for l in data.lines() {
        if let Some((id, path)) = l.strip_prefix("Input:").and_then(|s| s.split_once(':')) {
            if path.rsplit(['\\', '/']).next() == Some("main.tex") {
                tag = id.parse::<i64>().ok()?;
            }
        } else if let Some(p) = l.strip_prefix('{') {
            page = p.parse().unwrap_or(0);
        } else if l.starts_with('}') {
            page = 0;
        } else if page > 0
            && let Some((id, line)) = l
                .get(1..)
                .and_then(|s| s.split_once(':'))
                .and_then(|(s, _)| s.split_once(','))
            && id.parse().ok() == Some(tag)
            && let Ok(line) = line.parse::<i64>()
        {
            let k = d.chunks.partition_point(|c| c.line <= line);
            if k > 0 {
                *hits[k - 1].entry(page).or_default() += 1;
            }
        }
    }
    let mut starts = vec![];
    for (c, pages) in d.chunks.iter().zip(hits) {
        let threshold = (*pages.values().max()?).div_ceil(20).max(3);
        let mut p = *pages
            .iter()
            .filter(|(_, n)| **n >= threshold)
            .map(|(p, _)| p)
            .min()?;
        if c.openright && p % 2 == 0 {
            p = [p - 1, p + 1]
                .into_iter()
                .find(|k| pages.get(k).is_some_and(|&n| n >= 2))?;
        }
        if starts.last().is_some_and(|&last| last >= p) {
            return None;
        }
        starts.push(p);
    }
    Some(starts)
}
fn from_pdf(path: &Path, d: &Doc) -> Option<Vec<usize>> {
    if d.chunks
        .iter()
        .enumerate()
        .any(|(i, c)| !c.openright || c.part != 0 || c.chapter != i as i64)
    {
        return None;
    }
    let pdf = lopdf::Document::load(path).ok()?;
    let pages = pdf.get_pages();
    let root = pdf
        .catalog()
        .ok()?
        .get(b"Outlines")
        .ok()?
        .as_reference()
        .ok()?;
    let mut node = pdf
        .get_dictionary(root)
        .ok()?
        .get(b"First")
        .ok()?
        .as_reference()
        .ok()?;
    let mut starts = vec![];
    loop {
        let entry = pdf.get_dictionary(node).ok()?;
        let id = entry
            .get(b"Dest")
            .ok()?
            .as_array()
            .ok()?
            .first()?
            .as_reference()
            .ok()?;
        let p = pages.iter().find(|(_, obj)| **obj == id)?.0.to_owned() as usize;
        if p % 2 == 0 || starts.last().is_some_and(|&last| last >= p) {
            return None;
        }
        starts.push(p);
        let Ok(next) = entry.get(b"Next") else { break };
        node = next.as_reference().ok()?;
    }
    (starts.len() == d.chunks.len()).then_some(starts)
}
pub fn starts(dir: &Path, d: &Doc) -> Option<Vec<usize>> {
    if let Ok(file) = File::open(dir.join("main.synctex.gz")) {
        let mut bytes = vec![];
        if GzDecoder::new(file).read_to_end(&mut bytes).is_ok()
            && let Some(v) = from_sync(&String::from_utf8_lossy(&bytes), d)
        {
            return Some(v);
        }
    }
    from_pdf(&dir.join("main.pdf"), d)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_toc_links() {
        let d = crate::document::split("\\begin{document}\n\\chapter{A}\n\\chapter{B}").unwrap();
        let data = "Input:1:main.tex\n{1\nx1,2:1,1\nx1,3:1,2\n{3\nx1,2:2,2\nx1,2:2,3\nx1,2:2,4\n{5\nx1,3:3,2\nx1,3:3,3\nx1,3:3,4\n";
        assert_eq!(from_sync(data, &d), Some(vec![3, 5]));
    }
}
