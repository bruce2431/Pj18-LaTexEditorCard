//! Inverse SyncTeX search, using monotone line boxes to exclude running heads.
use crate::util::*;
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Copy)]
struct BoxRec {
    tag: i64,
    line: i64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    d: f64,
}
struct Index {
    pages: HashMap<i64, Vec<BoxRec>>,
    files: HashMap<i64, String>,
    k: f64,
    ox: f64,
    oy: f64,
}
struct Cached {
    file: PathBuf,
    mtime: u64,
    size: u64,
    index: Index,
}
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
fn parse(dir: &Path, tex: &str, path: &Path) -> Result<Index, String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| GzDecoder::new(f).read_to_end(&mut bytes))
        .map_err(|e| format!("SyncTeX 解析失败 {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut index = Index {
        pages: HashMap::new(),
        files: HashMap::new(),
        k: 1.,
        ox: 0.,
        oy: 0.,
    };
    let (mut mag, mut unit) = (1000., 1.);
    let toc = read(dir.join(tex))
        .lines()
        .position(|l| {
            l.split('%')
                .next()
                .unwrap_or("")
                .contains(r"\tableofcontents")
        })
        .map(|n| n as i64 + 1);
    let mut page = 0;
    let mut tags = vec![];
    for l in text.lines() {
        if let Some(raw) = l.strip_prefix("Input:") {
            if let Some((t, p)) = raw.split_once(':')
                && let Ok(tag) = t.parse::<i64>()
            {
                let p = p.replace('\\', "/");
                if p.ends_with(".toc") && toc.is_some() {
                    tags.push(tag);
                    index.files.insert(tag, tex.into());
                } else {
                    let path = dir.join(p.trim());
                    if let Ok(rel)=path.strip_prefix(dir)&&rel.components().all(|c|matches!(c,std::path::Component::Normal(n) if !n.to_string_lossy().starts_with('.')))&&rel.extension().is_some_and(|e|e.eq_ignore_ascii_case("tex")){
                        index.files.insert(tag,path_str(rel).replace('\\',"/"));
                    }
                }
            }
        } else if let Some(p) = l.strip_prefix('{') {
            page = p.parse().unwrap_or(0)
        } else if l.starts_with('}') {
            page = 0
        } else if page == 0 {
            if let Some((k, v)) = l.split_once(':')
                && let Ok(v) = v.trim().parse::<f64>()
            {
                match k {
                    "Magnification" if v > 0. => mag = v,
                    "Unit" if v > 0. => unit = v,
                    "X Offset" => index.ox = v,
                    "Y Offset" => index.oy = v,
                    _ => {}
                }
            }
        } else if let Some(row) = l.get(1..) {
            let mut vals = row.split([',', ':']).map(|t| t.parse::<i64>().ok());
            if let (Some(Some(tag)), Some(Some(mut line)), Some(Some(x)), Some(Some(y))) =
                (vals.next(), vals.next(), vals.next(), vals.next())
                && index.files.contains_key(&tag)
            {
                if tags.contains(&tag) {
                    line = toc.unwrap_or(line);
                }
                let mut next = || vals.next().flatten().unwrap_or(0) as f64;
                index.pages.entry(page).or_default().push(BoxRec {
                    tag,
                    line,
                    x: x as f64,
                    y: y as f64,
                    w: next(),
                    h: next(),
                    d: next(),
                });
            }
        }
    }
    index.k = unit / 65536. * (1000. / mag) * 72. / 72.27;
    Ok(index)
}
fn closest(data: &Index, page: i64, x: f64, y: f64) -> Option<(i64, String)> {
    let all = data.pages.get(&page)?;
    let mut rows: Vec<_> = all
        .iter()
        .filter(|r| r.w > 0. && r.h > 0. && r.h * data.k <= 45.)
        .collect();
    if rows.is_empty() {
        rows = all.iter().filter(|r| r.w > 0.).collect();
    }
    if rows.is_empty() {
        rows = all.iter().collect();
    }
    let vx = x / data.k - data.ox;
    let vy = y / data.k - data.oy;
    let tol = 2. / data.k;
    let mut best = None;
    let mut area = f64::MAX;
    for &r in &rows {
        let a = r.w * (r.h + r.d).max(1.);
        if r.w > 0.
            && r.x - tol <= vx
            && vx <= r.x + r.w + tol
            && r.y - r.h - tol <= vy
            && vy <= r.y + r.d + tol
            && a <= area
        {
            area = a;
            best = Some(r);
        }
    }
    rows.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut tails: Vec<usize> = vec![];
    let mut prev = vec![None; rows.len()];
    for (i, r) in rows.iter().enumerate() {
        let j = tails.partition_point(|&k| rows[k].line <= r.line);
        if j > 0 {
            prev[i] = Some(tails[j - 1]);
        }
        if j == tails.len() {
            tails.push(i)
        } else {
            tails[j] = i
        }
    }
    let mut k = *tails.last()?;
    let mut reference = rows[k];
    while let Some(i) = prev[k] {
        k = i;
        if (rows[i].y - vy).abs() <= (reference.y - vy).abs() {
            reference = rows[i]
        }
    }
    if let Some(r) = best {
        let line = all
            .iter()
            .filter(|a| a.tag == r.tag && a.x == r.x && a.y == r.y)
            .map(|a| a.line)
            .min()?;
        if line.abs_diff(reference.line) <= 15 {
            return Some((line, data.files[&r.tag].clone()));
        }
    }
    Some((reference.line, data.files[&reference.tag].clone()))
}
pub fn lookup(dir: &Path, tex: &str, page: i64, x: f64, y: f64) -> Value {
    let file = dir.join("main.synctex.gz");
    let mtime = ns(&file);
    let size = size(&file);
    if size == 0 {
        return json!({"ok":false,"error":"还没有 SyncTeX 数据，请先编译"});
    }
    let mut guard = CACHE.lock().unwrap();
    if guard
        .as_ref()
        .is_none_or(|v| v.file != file || v.mtime != mtime || v.size != size)
    {
        match parse(dir, tex, &file) {
            Ok(index) => {
                *guard = Some(Cached {
                    file,
                    mtime,
                    size,
                    index,
                })
            }
            Err(e) => return json!({"ok":false,"error":e}),
        }
    }
    match closest(&guard.as_ref().unwrap().index, page, x, y) {
        Some((line, name)) => json!({"ok":true,"line":line,"page":page,"texName":name}),
        None => json!({"ok":false,"error":"本页无源码映射（封面 / 目录 / 纯图片页）"}),
    }
}
