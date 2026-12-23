//! Single-source TeX splitting. Byte offsets are used for slicing and line offsets for SyncTeX.
use crate::{plan::commented, prep::read_group, util::*};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub type Counts = BTreeMap<String, i64>;
pub struct Doc {
    pub pre: String,
    pub front: String,
    pub line: i64,
    pub chunks: Vec<Chunk>,
}
#[derive(Default)]
pub struct Chunk {
    pub id: String,
    pub text: String,
    pub line: i64,
    pub chapter: i64,
    pub part: i64,
    pub openright: bool,
    pub counters: Counts,
    mark_ch: String,
    mark_sec: String,
    next: bool,
}
pub fn group(text: &str, i: usize) -> Option<(&str, usize)> {
    read_group(
        text.as_bytes(),
        text.len() - text.get(i..)?.trim_start().len(),
    )
}
pub fn clean(text: &str) -> String {
    text.lines()
        .map(|l| {
            let mut esc = false;
            for (i, c) in l.char_indices() {
                if c == '%' && !esc {
                    return &l[..i];
                }
                esc = c == '\\' && !esc;
            }
            l
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn title(text: &str, cmd: &str, last: bool) -> String {
    let mut result = "";
    for (pos, _) in text.match_indices(cmd) {
        if commented(text, pos) {
            continue;
        }
        let mut s = text[pos + cmd.len()..].trim_start();
        if s.starts_with('[') {
            let Some((_, tail)) = s.split_once(']') else {
                continue;
            };
            s = tail;
        }
        if let Some((t, _)) = group(s, 0) {
            result = t;
            if !last {
                break;
            }
        }
    }
    result.to_string()
}
const THEOREMS: [&str; 6] = [
    "theorem",
    "definition",
    "example",
    "lemma",
    "corollary",
    "proposition",
];
const COUNTERS: [&str; 7] = [
    "section",
    "subsection",
    "subsubsection",
    "figure",
    "table",
    "equation",
    "footnote",
];
fn snapshot(s: &str) -> Counts {
    let s = clean(s);
    let mut result = Counts::new();
    let mut sec = "";
    let mut sub = "";
    for m in re!(r"\\(?:section|subsection)\b\*?").find_iter(&s) {
        match m.as_str() {
            r"\section" => sec = &s[m.end()..],
            r"\subsection" => sub = &s[m.end()..],
            _ => {}
        }
    }
    let mut eq = 0;
    for c in re!(r"(?s)\\begin\{(equation|align|gather|multline|eqnarray|flalign|alignat)\}(.*?)\\end\{(?:equation|align|gather|multline|eqnarray|flalign|alignat)\}").captures_iter(&s){
        let numbered=|r:&str|!re!(r"\\(?:nonumber|notag)\b").is_match(r);
        if &c[1]=="equation" {eq+=numbered(&c[2]) as usize;}
        else {eq+=c[2].split(r"\\").filter(|r|!r.trim().is_empty()&&numbered(r)).count();}
    }
    for (k, n) in [
        (
            "section",
            re!(r"\\section\b\*?")
                .find_iter(&s)
                .filter(|m| !m.as_str().ends_with('*'))
                .count(),
        ),
        (
            "subsection",
            re!(r"\\subsection\b\*?")
                .find_iter(sec)
                .filter(|m| !m.as_str().ends_with('*'))
                .count(),
        ),
        (
            "subsubsection",
            re!(r"\\subsubsection\b\*?")
                .find_iter(sub)
                .filter(|m| !m.as_str().ends_with('*'))
                .count(),
        ),
        ("figure", s.matches(r"\begin{figure}").count()),
        ("table", s.matches(r"\begin{table}").count()),
        ("footnote", re!(r"\\footnote\b").find_iter(&s).count()),
        ("equation", eq),
    ] {
        result.insert(k.to_string(), n as i64);
    }
    for k in THEOREMS {
        result.insert(
            k.into(),
            sec.matches(&format!("\\begin{{{k}}}")).count() as i64,
        );
    }
    result
}
fn line(s: &str, pos: usize) -> i64 {
    s[..pos].bytes().filter(|&b| b == b'\n').count() as i64
}
pub fn split(src: &str) -> Result<Doc, &'static str> {
    let find = |s: &str, cmd: &str| {
        s.match_indices(cmd)
            .find(|(i, _)| !commented(s, *i))
            .map(|(i, _)| i)
    };
    let b = find(src, r"\begin{document}").ok_or("no_begin_document")?;
    let body = &src[b + r"\begin{document}".len()..];
    let body = &body[..find(body, r"\end{document}").unwrap_or(body.len())];
    if re!(r"\\appendix\b")
        .find_iter(body)
        .any(|m| !commented(body, m.start()))
    {
        return Err("has_appendix");
    }
    let mut marks: Vec<_> = re!(r"\\(chapter|part)\b(?:\s*\*)?")
        .captures_iter(body)
        .filter(|c| !commented(body, c.get(0).unwrap().start()))
        .map(|c| {
            (
                c.get(0).unwrap().start(),
                &c[1] == "chapter" && !c[0].contains('*'),
                &c[1] == "part",
            )
        })
        .collect();
    if marks.is_empty() {
        marks.push((0, false, false));
    }
    let mut d = Doc {
        pre: src[..b].into(),
        front: body[..marks[0].0].into(),
        line: line(src, b) + 1,
        chunks: vec![],
    };
    let (mut chapter, mut part) = (0, 0);
    for (i, &(a, numbered, is_part)) in marks.iter().enumerate() {
        let s = &body[a..marks.get(i + 1).map_or(body.len(), |m| m.0)];
        let mut cuts = vec![0];
        for m in re!(r"\\newpage\b").find_iter(s) {
            if !commented(s, m.start())
                && !s[..m.start()].trim().is_empty()
                && re!(r"^(?:\s|%[^\n]*\n)*\\(?:section|subsection)\b").is_match(&s[m.end()..])
            {
                cuts.push(m.end());
            }
        }
        cuts.push(s.len());
        for (j, pair) in cuts.windows(2).enumerate() {
            let start = pair[0];
            let text = &s[start..pair[1]];
            let id = if j == 0 {
                format!("ch{}", i + 1)
            } else {
                format!("ch{}_{}", i + 1, j + 1)
            };
            let mut c = Chunk {
                id,
                text: text.into(),
                line: d.line + line(body, a + start),
                chapter,
                part,
                openright: j == 0,
                ..Default::default()
            };
            if j > 0 {
                c.counters = snapshot(&s[..start]);
                c.mark_ch = title(s, r"\chapter", false);
                c.next = re!(r"^(?:\s|%[^\n]*\n)*\\section\b\s*(\*?)")
                    .captures(text)
                    .is_some_and(|m| m[1].is_empty());
                c.mark_sec = if c.next {
                    title(text, r"\section", false)
                } else {
                    title(&s[..start], r"\section", true)
                };
            } else if numbered {
                chapter += 1;
            }
            d.chunks.push(c);
        }
        if is_part {
            part += 1;
        }
    }
    Ok(d)
}
impl Doc {
    pub fn map(&self) -> Vec<Value> {
        let mut map = Vec::new();
        if !self.front.trim().is_empty() {
            map.push(json!({"name":"front.tex","line":self.line}));
        }
        map.extend(
            self.chunks
                .iter()
                .map(|c| json!({"name":format!("{}.tex",c.id),"line":c.line})),
        );
        map
    }
    pub fn decouple(&self) -> bool {
        let pre = clean(&self.pre);
        let bad = re!(
            r"\\(?:pagenumbering|frontmatter|mainmatter|backmatter|fancyhead|fancyfoot|fancyhf)\b"
        );
        re!(r"\\documentclass\s*(?:\[[^\]]*\])?\s*\{(?:ctexbook|book|ctexrep|report|ctexart|article)\}").is_match(&pre)
        && !re!(r"fancyhdr|titleps|scrlayer-scrpage|scrpage2|\\ps@").is_match(&pre)
        && !bad.is_match(&clean(&self.front)) && self.chunks.iter().all(|c|!bad.is_match(&clean(&c.text)))
    }
}
impl Chunk {
    pub fn inject(&self, page: usize) -> String {
        let set =
            |n: &str, v: i64| format!(r"\ifcsname c@{n}\endcsname\setcounter{{{n}}}{{{v}}}\fi");
        let mut s = set("chapter", self.chapter) + &format!(r"\setcounter{{page}}{{{page}}}");
        if self.part > 0 {
            s += &set("part", self.part)
        }
        for n in COUNTERS.into_iter().chain(THEOREMS) {
            if let Some(&v) = self.counters.get(n)
                && v != 0
            {
                s += &set(n, v)
            }
        }
        if !self.mark_sec.is_empty() || !self.mark_ch.is_empty() {
            s += r"\ifcsname CTEX@ifnametrue\endcsname\csname CTEX@ifnametrue\endcsname \fi"
        }
        let sm = format!(
            r"\ifcsname sectionmark\endcsname\sectionmark{{{}}}\fi",
            self.mark_sec
        );
        if !self.mark_sec.is_empty() {
            let count = self.counters["section"];
            if self.next {
                s += &set("section", count + 1)
            }
            s += &sm;
            if self.next {
                s += &set("section", count)
            }
        }
        if !self.mark_ch.is_empty() {
            s += &format!(
                r"\ifcsname chaptermark\endcsname\chaptermark{{{}}}\fi",
                self.mark_ch
            )
        }
        if !self.mark_sec.is_empty() {
            s += &sm
        }
        s
    }
    fn uses(&self, k: &str) -> bool {
        let t = &self.text;
        match k {
            "section"=>true,
            "subsection"=>!self.next&&re!(r"\\sub(?:sub)?section\b|\{subsection\}|\\thesubsection").is_match(t),
            "subsubsection"=>!self.next&&re!(r"\\subsubsection\b|\{subsubsection\}|\\thesubsubsection").is_match(t),
            "table"=>re!(r"\\begin\{(?:long)?table|\{table\}|\\thetable").is_match(t),
            "figure"=>re!(r"\\begin\{figure|\{figure\}|\\thefigure").is_match(t),
            "equation"=>re!(r"\\begin\{(?:sub)?(?:equation|align|gather|multline|flalign|alignat|eqnarray)\}|\{equation\}|\\theequation").is_match(t),
            "footnote"=>re!(r"\\footnote|\{footnote\}|\\thefootnote").is_match(t),
            _=>re!(r"\{(?:theorem|definition|example|lemma|corollary|proposition)\}|\\the(?:theorem|definition|example|lemma|corollary|proposition)\b").is_match(t),
        }
    }
    // Preserve the v4 cache format, including its sorted counter representation.
    pub fn fingerprint(&self, pre: &str, all: bool) -> String {
        let counts: Vec<_> = self
            .counters
            .iter()
            .filter(|(k, _)| all || self.uses(k))
            .map(|(k, v)| format!("('{k}', {v})"))
            .collect();
        let mut s = format!("{pre}\0{}", self.text);
        if !counts.is_empty() {
            s += &format!("\0[{}]", counts.join(", "));
        }
        hash(s)
    }
}
pub fn xref(t: &str, labels: &HashMap<String, String>, stamp: bool) -> Option<String> {
    let own: BTreeSet<_> = re!(r"\\label\s*\{([^{}]*)\}")
        .captures_iter(t)
        .map(|c| c[1].trim().to_string())
        .collect();
    let mut names = BTreeSet::new();
    for c in re!(r"\\([A-Za-z]*ref)\s*\*?\s*\{([^{}]*)\}").captures_iter(t) {
        if &c[1] == "href" {
            continue;
        }
        for n in c[2].split(',').map(str::trim) {
            if !n.is_empty() && !own.contains(n) {
                names.insert(n.to_owned());
            }
        }
    }
    let mut s = String::new();
    for n in names {
        let label = labels.get(&n).map(String::as_str).unwrap_or("");
        let masked = re!(r"^(\\newlabel\{[^{}]*\}\{\{[^{}]*\})\{[^{}]*\}").replace(label, "$1{*}");
        s += &format!("{}\0{}\0", n, if stamp { &masked } else { label });
    }
    (!s.is_empty()).then(|| hash(s))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counters_and_lines() {
        let d=split("\\begin{document}\n%\\chapter{skip}\n\\chapter{一}\n\\section{甲}\\begin{align}a\\\\b\\notag\\end{align}\n\\newpage\n\\subsection{乙}\n\\chapter*{丙}").unwrap();
        assert_eq!(d.chunks.len(), 3);
        let c = &d.chunks[1];
        assert_eq!(
            (
                c.chapter,
                c.line,
                c.counters["equation"],
                c.counters["section"]
            ),
            (1, 5, 1, 1)
        );
        assert!(!c.openright);
        assert!(c.inject(1).contains(r"\sectionmark{甲}"));
    }
    #[test]
    fn shape() {
        assert_eq!(split("x").err(), Some("no_begin_document"));
        assert_eq!(
            split(r"\begin{document}\appendix").err(),
            Some("has_appendix")
        );
    }
}
