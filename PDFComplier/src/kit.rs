//! Recover digit glyphs and running header coordinates from the TeX calibration pages.
use crate::{
    pdf, prep,
    tex::{self, Tools},
    util::*,
};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

pub struct Kit {
    pub info: pdf::KitInfo,
    pub width: f64,
    pub height: f64,
    pub pdf: String,
}
fn extract(path: &Path, key: &str, twoside: bool) -> Option<Value> {
    let doc = lopdf::Document::load(path).ok()?;
    let mut positions = HashMap::new();
    let mut fonts = json!({});
    for (i, id) in doc.get_pages().into_values().enumerate() {
        let raw = doc.get_page_content(id);
        let s = String::from_utf8_lossy(&raw);
        let cm = re!(r"1\s+0\s+0\s+1\s+(-?\d+(?:\.\d+)?)\s+(-?\d+(?:\.\d+)?)\s+cm");
        let coord = |c: &regex::Captures, k: usize| c[k].parse::<f64>().ok();
        let origin = cm.captures(&s)?;
        let (ox, oy) = (coord(&origin, 1)?, coord(&origin, 2)?);
        for m in re!(r"(?s)/FKIT\s*<<\s*/K\s*\(([^)]+)\)\s*>>\s*BDC(.*?)EMC").captures_iter(&s) {
            let key = &m[1];
            let mut iter = cm.captures_iter(&m[2]);
            let first = iter.next()?;
            let last = iter.last()?;
            let (x, y, end) = (
                ox - coord(&first, 1)?,
                oy - coord(&first, 2)?,
                ox + coord(&last, 1)?,
            );
            positions.insert(key.to_string(), (x, y, end));
            if matches!(key, "DIGS" | "BDIGS" | "SDIGS") {
                let tf = re!(r"(/F\d+)\s+(-?\d+(?:\.\d+)?)\s+Tf").captures(&m[2])?;
                let hex: String = re!(r"<([a-fA-F0-9]+)>")
                    .captures_iter(&m[2])
                    .map(|h| h[1].to_string())
                    .collect();
                if !matches!(hex.len(), 20 | 40) {
                    return None;
                }
                let step = hex.len() / 10;
                let cids: Vec<_> = (0..10).map(|j| &hex[j * step..(j + 1) * step]).collect();
                fonts[key] = json!({"page_idx":i,"font_key":&tf[1],"base_size":coord(&tf,2)?,"digit_w":(end-x)/10.,"cids":cids});
            }
        }
    }
    if fonts.as_object()?.len() != 3 {
        return None;
    }
    let p = positions.get("PFOOT")?;
    let op = positions.get("OPG")?;
    let om = positions.get("OMK")?;
    let ep = positions.get("EPG").unwrap_or(op);
    let em = positions.get("EMK").unwrap_or(om);
    let (w, h) = prep::pdf_first_page_dims_pt(path)?;
    Some(
        json!({"ver":1,"hash":key,"symmetric":true,"twoside":twoside,"page_size":[w*72./72.27,h*72./72.27],
        "fonts":fonts,"plain_cx":(p.0+p.2)/2.,"plain_y":p.1,"even_pg_x":ep.0,"even_mk_rx":em.2,
        "odd_mk_lx":om.0,"odd_pg_rx":op.2,"head_y":op.1}),
    )
}
pub fn ensure(dir: &Path, tools: &Tools, pre: &str) -> Option<Kit> {
    let rel = ".build/floria/kit";
    let base = dir.join(rel);
    let path = base.join("kit.pdf");
    let meta = base.join("kit_info.json");
    let stripped = tex::stripped(pre, "", true);
    let key = hash(format!("1\0{stripped}"));
    let mut result = json(&meta);
    if !path.is_file() || result["ver"] != 1 || result["hash"] != key {
        let make = |p: &str| {
            tools.helper(
                dir,
                rel,
                "kit",
                &format!("{p}\n{}", include_str!("../templates/kit.inc")),
            )
        };
        if make(&stripped).is_err() {
            make(&tex::strip_packages(pre, &["hyperref"])).ok()?;
        }
        let data = read(base.join("kit.kmeta"));
        let value = |s: &str| {
            data.lines()
                .find_map(|l| l.strip_prefix(s))?
                .trim()
                .trim_end_matches("pt")
                .parse::<f64>()
                .ok()
        };
        let two = value("TWOSIDE")? == 1.;
        result = if two && (value("ODDSIDE")? - value("EVENSIDE")?).abs() > 0.5 {
            json!({"ver":1,"hash":key,"symmetric":false})
        } else {
            extract(&path, &key, two)?
        };
        atom(meta, result.to_string()).ok()?;
    }
    if result["symmetric"] != true {
        return None;
    }
    Some(Kit {
        pdf: path_str(&path),
        width: result["page_size"][0].as_f64()?,
        height: result["page_size"][1].as_f64()?,
        info: serde_json::from_value(result).ok()?,
    })
}
pub fn fmeta(path: &Path) -> Option<pdf::FmetaSpec> {
    let mut f = pdf::FmetaSpec {
        pages: vec![],
        has_atlas: false,
        ftoc_pages: None,
        fpr_pages: None,
    };
    let mut n = 0;
    let list = |s: &str| s.split(',').filter_map(|w| w.trim().parse().ok()).collect();
    for line in read(path).lines() {
        if let Some((a, b)) = line.strip_prefix("PATCH").and_then(|s| s.split_once('|')) {
            f.ftoc_pages = Some(list(a));
            f.fpr_pages = Some(list(b));
        }
        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["P", _, style, l, r] => {
                f.pages
                    .push((style.to_string(), l.parse().ok()?, r.parse().ok()?))
            }
            ["HAS_ATLAS", "1"] => f.has_atlas = true,
            ["BODY_PAGES", pages] => n = pages.parse::<usize>().ok()?,
            _ => {}
        }
    }
    (n > 0 && f.pages.len() == n).then_some(f)
}
