//! Reuse independent TikZ / chemfig drawings without shifting source lines.
use crate::{
    document::{clean, group},
    plan::commented,
    tex::{Tools, strip_packages},
    util::*,
};
use rayon::prelude::*;
use std::{collections::BTreeMap, path::Path};

struct Drawing<'a> {
    start: usize,
    end: usize,
    code: &'a str,
    config: String,
    key: String,
}
fn scoped(s: &str) -> String {
    let mut stack = vec![String::new()];
    let mut skip = 0;
    for m in re!(r"\\setchemfig\b|\\.|%[^\n]*|[{}]").find_iter(s) {
        if m.start() < skip {
            continue;
        }
        let n = stack.len();
        match m.as_str() {
            "{" => stack.push(stack[n - 1].clone()),
            "}" if n > 1 => {
                stack.pop();
            }
            r"\setchemfig" => {
                if let Some((g, e)) = group(s, m.end()) {
                    stack[n - 1] = format!(
                        "{}\\setchemfig{{{g}}}",
                        if n > 1 { &stack[n - 2] } else { "" }
                    );
                    skip = e;
                }
            }
            _ => {}
        }
    }
    stack.pop().unwrap()
}
fn spans<'a>(pre: &str, s: &'a str) -> Vec<Drawing<'a>> {
    let mut result = vec![];
    let mut skip = 0;
    let sig = hash(format!("1\0{}", clean(pre)));
    for m in re!(r"\\begin\s*\{tikzpicture\}|\\schemestart\b|\\chemfig\b\*?").find_iter(s) {
        let i = m.start();
        if i < skip || commented(s, i) {
            continue;
        }
        let mut at = m.end();
        let mut nested = false;
        if m.as_str().starts_with(r"\chemfig") {
            at = s.len() - s[at..].trim_start().len();
            if s[at..].starts_with('[') {
                let mut depth = 0;
                let mut done = false;
                for x in re!(r"\\.|[\[\]]").find_iter(&s[at..]) {
                    match x.as_str() {
                        "[" => depth += 1,
                        "]" => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        at += x.end();
                        done = true;
                        break;
                    }
                }
                if !done {
                    continue;
                }
            }
            let Some((_, e)) = group(s, at) else { continue };
            skip = e;
        } else {
            let pair = if m.as_str().starts_with(r"\begin") {
                re!(r"\\(?:begin|end)\s*\{tikzpicture\}")
            } else {
                re!(r"\\scheme(?:start|stop)\b")
            };
            let mut depth = 1;
            for x in pair.find_iter(&s[at..]) {
                if commented(s, at + x.start()) {
                    continue;
                }
                if x.as_str().starts_with(r"\begin") || x.as_str().ends_with("start") {
                    nested = true;
                    depth += 1
                } else {
                    depth -= 1
                }
                if depth == 0 {
                    skip = at + x.end();
                    break;
                }
            }
            if depth != 0 {
                break;
            }
        }
        let code = &s[i..skip];
        if nested||re!(r"remember\s+picture|\boverlay\b|#1|#2|\\def\\|@\{|\\(?:ref|pageref|eqref|autoref|cref|Cref|cite|label|footnote|href|url|thepage|thechapter|thesection|thefigure|thetable|tikzmark|newcommand|renewcommand|chemmove|includegraphics|input)\b").is_match(code)
            ||re!(r"\\(?:(?:new|renew)command|def|chemname|polymerdelim)\b").is_match(tail(&s[..i],120)){continue}
        let config = if code.contains(r"\chemfig") || code.contains(r"\schemestart") {
            scoped(&s[..i])
        } else {
            String::new()
        };
        let key = hash(format!("{}\0{config}\0{code}", &sig[..12]))[..20].to_string();
        result.push(Drawing {
            start: i,
            end: skip,
            code,
            config,
            key,
        });
    }
    result
}
fn dims(base: &Path, k: &str) -> Option<[f64; 3]> {
    if !base.join(format!("{k}.pdf")).is_file() {
        return None;
    }
    read(base.join(format!("{k}.dp")))
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()
        .ok()?
        .try_into()
        .ok()
}
fn batch(tools: &Tools, dir: &Path, pre: &str, idx: usize, items: &[&Drawing]) -> Option<()> {
    let rel = format!(".build/floria/tikz/_batch_{}_{}", std::process::id(), idx);
    let mut src = strip_packages(pre, &["hyperref"]) + include_str!("../templates/tikz.inc");
    for d in items {
        src += &format!(
            "\n{{{}\n\\begin{{FloriaTikzBox}}{{{}}}\n{}\n\\end{{FloriaTikzBox}}\n}}\n",
            d.config, d.key, d.code
        );
    }
    src += "\\end{document}\n";
    tools.helper(dir, &rel, "batch", &src).ok()?;
    let tmp = dir.join(rel);
    let doc = lopdf::Document::load(tmp.join("batch.pdf")).ok()?;
    let meta = read(tmp.join("batch.tmeta"));
    let lines: Vec<_> = meta.lines().filter(|s| s.starts_with("T ")).collect();
    if lines.len() != items.len() || doc.get_pages().len() != lines.len() {
        return None;
    }
    let base = tmp.parent()?;
    for (i, d) in items.iter().enumerate() {
        let mut words = lines[i].split_whitespace().skip(1);
        if words.next()? != d.key {
            return None;
        }
        let mut pt = || words.next()?.trim_end_matches("pt").parse::<f64>().ok();
        let (w, h, dp) = (pt()?, pt()?, pt()?);
        let mut page = doc.clone();
        let delete: Vec<_> = (1..=items.len() as u32)
            .filter(|&n| n != i as u32 + 1)
            .collect();
        page.delete_pages(&delete);
        page.prune_objects();
        let mut bytes = Vec::new();
        page.save_to(&mut bytes).ok()?;
        atom(base.join(format!("{}.pdf", d.key)), bytes).ok()?;
        atom(
            base.join(format!("{}.dp", d.key)),
            format!("{dp:.5} {w:.5} {:.5}\n", h + dp),
        )
        .ok()?;
    }
    Some(())
}
pub fn prepare(tools: &Tools, dir: &Path, pre: &str, text: &str) -> String {
    if !text.contains("tikzpicture")
        && !text.contains(r"\chemfig")
        && !text.contains(r"\schemestart")
    {
        return text.into();
    }
    let all = spans(pre, text);
    let base = dir.join(".build/floria/tikz");
    let mut misses = BTreeMap::new();
    for d in &all {
        if dims(&base, &d.key).is_none() {
            misses.insert(&d.key, d);
        }
    }
    let jobs: Vec<_> = misses.into_values().collect();
    let n = jobs.len().div_ceil(15).clamp(1, 6);
    jobs.par_chunks(jobs.len().div_ceil(n).max(1))
        .enumerate()
        .for_each(|(i, items)| {
            batch(tools, dir, pre, i, items);
        });
    let mut pos = 0;
    let mut result = String::new();
    for d in all {
        let Some([dp, w, h]) = dims(&base, &d.key) else {
            continue;
        };
        result += &text[pos..d.start];
        result += &format!(r"\FloriaPdf{{{dp:.4}pt}}{{{w:.4}pt}}{{{h:.4}pt}}");
        result += &"%\n".repeat(d.code.matches('\n').count());
        result += &format!("{{.build/floria/tikz/{}.pdf}}", d.key);
        pos = d.end;
    }
    result + &text[pos..]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guarded() {
        let s = "\\setchemfig{a}{\\setchemfig{b}\\chemfig{C}}\\chemfig{D}\n\\begin{tikzpicture}\\ref{x}\\end{tikzpicture}";
        let a = spans("", s);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].config, r"\setchemfig{a}\setchemfig{b}");
        assert_eq!(a[1].config, r"\setchemfig{a}");
    }
}
