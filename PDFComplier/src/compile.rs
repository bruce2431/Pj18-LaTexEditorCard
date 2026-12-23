//! One pass per changed chunk on symmetric pages. Classic layouts iterate to convergence.
//! Dirty markers outlive failed jobs so reverting the input can never validate a partial chunk.
use crate::{
    diagrams,
    document::{self, Doc, xref},
    kit, pdf, postchunk, prep, runner, synctex,
    tex::{Tools, Wrapper},
    toc::{self, Toc},
    util::*,
};
use serde_json::{Value, json};
use std::{collections::HashSet, fs, io, path::Path, time::Instant};

#[derive(Debug)]
pub struct Failure(pub &'static str, pub String);
type Res<T> = Result<T, Failure>;
impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self("build_io", e.to_string())
    }
}
impl From<String> for Failure {
    fn from(s: String) -> Self {
        Self("chunk_compile_failed", s)
    }
}
pub const CACHE: &str = ".build/.floria_fast.json";
const LAST: &str = ".build/floria/last_ok.json";
fn source(dir: &Path, bytes: &[u8]) -> (String, String) {
    let mut items = vec![];
    if let Ok(rd) = fs::read_dir(dir.join("image")) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file() {
                items.push((
                    entry.file_name().to_string_lossy().into_owned(),
                    size(&p),
                    ns(&p),
                ));
            }
        }
    }
    items.sort();
    let mut images = String::new();
    for (name, len, mt) in items {
        images += &format!("\0{name}{len}:{mt}");
    }
    (hash([bytes, images.as_bytes()].concat()), hash(images))
}
fn complete(dir: &Path, id: &str, stamp: bool, front: bool) -> bool {
    let root = out(dir, id);
    if root.join(".dirty").exists()
        || size(root.join("chapter.pdf")) == 0
        || (!front && !root.join("wrapper.toc").is_file())
    {
        return false;
    }
    let limit = if stamp {
        let Some(fm) = kit::fmeta(&root.join("wrapper.fmeta")) else {
            return false;
        };
        Some(fm.pages.len() as i64)
    } else {
        None
    };
    let slim = root.join("wrapper.synctex.slim");
    if fs::read(&slim).is_ok_and(|b| b.ends_with(b"FLORIA_SLIM_END\n")) {
        return true;
    }
    postchunk::build_slim_synctex(
        &root.join("wrapper.synctex.gz"),
        &slim,
        &format!("{id}.tex"),
        limit,
    )
    .is_ok()
}
fn aggregate(
    dir: &Path,
    d: &Doc,
    starts: &[usize],
    base: &[usize],
    front: bool,
    images: bool,
) -> Res<prep::PrepResult> {
    let ids = d.chunks.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    let deltas = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), starts[i] as i64 - base[i] as i64))
        .collect();
    let result = prep::run(&prep::PrepSpec {
        book_dir: path_str(dir),
        chunk_ids: ids,
        deltas: Some(deltas),
        include_front: front,
        write_agg_aux: true,
        scan_images: images,
        upgrade_tikz_dp: images,
    })?;
    let aux = dir.join(".build/floria/agg/main.aux");
    if result.labels.is_empty() && size(&aux) > 0 {
        atom(aux, b"")?;
    }
    Ok(result)
}
fn pages(dir: &Path, id: &str, stamp: bool) -> Res<usize> {
    let root = out(dir, id);
    let n = if stamp {
        kit::fmeta(&root.join("wrapper.fmeta")).map(|f| f.pages.len())
    } else {
        lopdf::Document::load(root.join("chapter.pdf"))
            .ok()
            .map(|doc| doc.get_pages().len())
    };
    n.filter(|&n| n > 0)
        .ok_or_else(|| Failure("chunk_pages_unreadable", format!("无法读取 {id} 页数")))
}
fn master(raw: &[String], starts: &[usize], base: &[usize]) -> Toc {
    let mut t = Toc::default();
    for (i, s) in raw.iter().enumerate() {
        t.push(s, starts[i] as i64 - base[i] as i64);
    }
    t
}
fn dirty(dir: &Path, id: &str) -> io::Result<()> {
    let path = out(dir, id);
    fs::create_dir_all(&path)?;
    atom(path.join(".dirty"), b"1")
}
fn commit(dir: &Path, pdf: &Path, sync: &Path) -> io::Result<()> {
    // Swap the PDF last: clients observe its mtime as the publication signal.
    let old = dir.join("main.synctex.gz");
    let backup = dir.join(".build/_floria_prev.synctex.gz");
    let existed = old.is_file();
    if existed {
        fs::copy(&old, &backup)?;
    }
    fs::rename(sync, &old)?;
    if let Err(e) = fs::rename(pdf, dir.join("main.pdf")) {
        if existed {
            fs::rename(&backup, old)?;
        } else {
            fs::remove_file(old)?;
        }
        return Err(e);
    }
    if existed {
        let _ = fs::remove_file(backup);
    }
    Ok(())
}
pub struct Build<'a> {
    pub dir: &'a Path,
    pub tools: &'a Tools,
    pub timings: Vec<Value>,
    pub log: String,
    pub warm: bool,
}
impl Build<'_> {
    fn execute(&mut self, jobs: Vec<runner::ChunkJob>) -> Res<bool> {
        for job in &jobs {
            dirty(self.dir, &job.cid)?;
        }
        let mut predicted = false;
        let mut failure = None;
        for r in self.tools.batch(self.dir, jobs)? {
            let mut t = serde_json::to_value(&r).unwrap();
            for k in ["out", "pdf", "synctex", "body_pages"] {
                t.as_object_mut().unwrap().remove(k);
            }
            t["engine"] = json!("rust");
            self.timings.push(t);
            if r.cid == "front_spec" {
                predicted = r.ok;
                continue;
            }
            if !r.ok {
                self.log += &format!("[编译失败] {}\n{}\n", r.cid, tail(&r.out, 6000));
                failure = Some(Failure(
                    if r.cid == "front" {
                        "front_compile_failed"
                    } else {
                        "chunk_compile_failed"
                    },
                    format!("块编译失败：{}", r.cid),
                ));
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
        Ok(predicted)
    }
    pub fn run(&mut self) -> Res<Value> {
        let dir = self.dir;
        let t0 = Instant::now();
        fs::create_dir_all(dir.join(".build/floria/chunks"))?;
        let bytes = fs::read(dir.join("main.tex"))
            .map_err(|_| Failure("no_main_tex", "找不到可读的 main.tex".into()))?;
        let (src, img) = source(dir, &bytes);
        let cache = json(dir.join(CACHE));
        let last = json(dir.join(LAST));
        let pdf_path = dir.join("main.pdf");
        let sync_path = dir.join("main.synctex.gz");
        let same = cache["ver"] == 4
            && last["src"] == src
            && last["pdf_mtime_ns"] == ns(&pdf_path)
            && last["pdf_size"] == size(&pdf_path)
            && last["synctex_mtime_ns"] == ns(&sync_path)
            && pdf_path.is_file()
            && sync_path.is_file();
        if same {
            self.log = "[编译链] 源码未变化，复用现有成品".into();
            if self.warm {
                crate::warm::from_cache(dir, self.tools, &cache);
            }
            return Ok(
                json!({"pages":last["pages"],"noop":true,"phases":{},"chunks":null,"by":"page"}),
            );
        }
        let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
        let d = document::split(&text).map_err(|code| {
            Failure(
                code,
                match code {
                    "has_appendix" => r"文档含 \appendix，按章切块无法复现附录编号",
                    _ => r"main.tex 里没有 \begin{document}",
                }
                .into(),
            )
        })?;
        let n = d.chunks.len();
        let kit = if d.decouple() {
            kit::ensure(dir, self.tools, &d.pre)
        } else {
            None
        };
        let stamp = kit.is_some();
        let compatible = cache["ver"] == 4 && cache["decoupled"] == stamp;
        let images_changed = cache["images"].as_str().is_some_and(|s| s != img);
        let rows = cache["chunks"].as_array();
        let old: Vec<_> = d
            .chunks
            .iter()
            .map(|c| {
                rows.and_then(|v| v.iter().find(|r| r["id"] == c.id))
                    .unwrap_or(&Value::Null)
            })
            .collect();
        let mut front = number(&cache["front"]);
        let mut starts: Vec<_> = old.iter().map(|r| number(&r["start"]).max(1)).collect();
        if rows.is_none()
            && let Some(seed) = crate::seed::starts(dir, &d)
        {
            starts = seed;
            front = starts[0] - 1;
        }
        let mut base: Vec<_> = old.iter().map(|r| number(&r["base_page"]).max(1)).collect();
        if !stamp {
            base.clone_from(&starts);
        }
        let mut agg = aggregate(dir, &d, &starts, &base, stamp && front > 0, true)?;
        let images = std::mem::take(&mut agg.images);
        let wrap = Wrapper {
            dir,
            pre: &d.pre,
            images: &images,
            stamp,
        };
        let mut todo = vec![];
        let mut keys = vec![];
        let mut refs = vec![];
        let mut raw = vec![];
        for (i, c) in d.chunks.iter().enumerate() {
            let key = c.fingerprint(&d.pre, false);
            let x = xref(&c.text, &agg.labels, stamp);
            let r = old[i];
            let valid = compatible
                && number(&r["pages"]) > 0
                && (r["built"] == key || r["built"] == c.fingerprint(&d.pre, true))
                && r["xref"] == json!(x)
                && r["chapter"].as_i64().is_none_or(|v| v == c.chapter)
                && r["marks"].as_str().is_none_or(|s| {
                    s == hash(c.inject(1).split(r"\ifcsname CTEX").nth(1).unwrap_or(""))
                })
                && r["part"].as_i64().is_none_or(|v| v == c.part)
                && !(images_changed && c.text.contains(r"\includegraphics"))
                && complete(dir, &c.id, stamp, false);
            if !valid {
                todo.push(i);
                if stamp {
                    base[i] = if re!(r"\\(?:page|vpage|cpage)ref\b").is_match(&c.text) {
                        match starts[i] {
                            1000.. => 1001,
                            100.. => 101,
                            10.. => 11,
                            _ => 1,
                        }
                    } else {
                        1
                    };
                }
            }
            keys.push(key);
            refs.push(x);
            raw.push(read(out(dir, &c.id).join("wrapper.toc")));
        }
        let mut rebuilt = HashSet::new();
        let has_front = !d.front.trim().is_empty();
        let mut front_key = if compatible
            && front > 0
            && has_front
            && complete(dir, "front", stamp, true)
            && !(images_changed && d.front.contains(r"\includegraphics"))
        {
            cache[if stamp {
                "front_struct_hash"
            } else {
                "front_hash"
            }]
            .as_str()
            .unwrap_or("")
            .to_string()
        } else {
            String::new()
        };
        let mut counts = vec![0; n];
        let mut done = false;
        let mut warm_prefix = None;
        for round in 0..4 {
            let mut jobs = vec![];
            if !stamp {
                base.clone_from(&starts);
            }
            for &i in &todo {
                let c = &d.chunks[i];
                let text = diagrams::prepare(self.tools, dir, &d.pre, &c.text);
                let mut job = wrap.job(&c.id, &text, &c.inject(base[i]), None)?;
                if !rebuilt.contains(&i)
                    && let Some(ch) = old[i]["chapter"].as_i64()
                {
                    if ch != c.chapter {
                        job.counter_deltas.insert("chapter".into(), c.chapter - ch);
                    }
                    for (k, &v) in &c.counters {
                        let prev = old[i]["counters"][k].as_i64().unwrap_or(0);
                        if v != prev {
                            job.counter_deltas.insert(k.clone(), v - prev);
                        }
                    }
                }
                if self.warm {
                    warm_prefix = Some(job.wrapper_stripped.clone());
                }
                jobs.push(job);
            }
            let mut guess = None;
            if round == 0
                && stamp
                && has_front
                && !todo.is_empty()
                && let Some(t) = toc::predict(&d, &raw, &todo, &starts, &base)
            {
                let k = t.key(&d, true);
                if k != front_key {
                    let job = wrap.job(
                        "front_spec",
                        &d.front,
                        r"\setcounter{page}{1}",
                        Some(t.wrapped),
                    )?;
                    jobs.push(job);
                    guess = Some(k);
                }
            }
            let predicted = self.execute(jobs)?;
            for &i in &todo {
                rebuilt.insert(i);
                let id = &d.chunks[i].id;
                let path = out(dir, id).join("wrapper.toc");
                if !path.is_file() {
                    return Err(Failure(
                        "chunk_pages_unreadable",
                        format!("缺少 {id} 目录数据"),
                    ));
                }
                raw[i] = read(path);
            }
            for (i, c) in d.chunks.iter().enumerate() {
                if counts[i] == 0 || todo.contains(&i) {
                    counts[i] = pages(dir, &c.id, stamp)?;
                }
            }
            let est = if stamp {
                toc::layout(&d, &counts, front)
            } else {
                starts.clone()
            };
            let t = master(&raw, &est, &base);
            let key = t.key(&d, stamp);
            if !has_front {
                front = 0;
            } else if front_key != key {
                if predicted && guess.as_ref() == Some(&key) {
                    dirty(dir, "front")?;
                    for e in fs::read_dir(out(dir, "front_spec"))?.flatten() {
                        if e.file_type()?.is_file() {
                            fs::copy(e.path(), out(dir, "front").join(e.file_name()))?;
                        }
                    }
                    fs::copy(
                        dir.join(".build/floria/chunks/front_spec.tex"),
                        dir.join(".build/floria/chunks/front.tex"),
                    )?;
                } else {
                    let seed = if stamp { t.wrapped } else { t.text };
                    self.execute(vec![wrap.job(
                        "front",
                        &d.front,
                        r"\setcounter{page}{1}",
                        Some(seed),
                    )?])?;
                }
                front = pages(dir, "front", stamp)?;
                front_key = key;
            }
            let new_starts = toc::layout(&d, &counts, front);
            agg = aggregate(dir, &d, &new_starts, &base, stamp && front > 0, false)?;
            todo.clear();
            for (i, c) in d.chunks.iter().enumerate() {
                let new_ref = xref(&c.text, &agg.labels, stamp);
                let unresolved = round == 0
                    && new_ref.is_some()
                    && re!(r"Reference \x60([^']*)' .*undefined")
                        .captures_iter(&read(out(dir, &c.id).join("wrapper.log")))
                        .any(|m| agg.labels.contains_key(&m[1]));
                if (!stamp && starts[i] != new_starts[i]) || refs[i] != new_ref || unresolved {
                    todo.push(i);
                }
                refs[i] = new_ref;
            }
            starts = new_starts;
            if todo.is_empty() {
                done = true;
                break;
            }
        }
        if !done {
            return Err(Failure(
                "layout_unstable",
                "页码或交叉引用 4 轮后仍未收敛".into(),
            ));
        }
        let t = master(&raw, &starts, &base);
        let bookmarks = t.outline.len();
        let mut parts = vec![];
        let mut items = vec![];
        let mut pos = 0;
        let mut all = vec![];
        if front > 0 {
            all.push(("front", 1, front, d.line));
        }
        for (i, c) in d.chunks.iter().enumerate() {
            all.push((&c.id, starts[i], counts[i], c.line));
        }
        for &(id, start, pages, line) in &all {
            let root = out(dir, id);
            let path = root.join("chapter.pdf");
            if start > pos + 1 {
                let (width, height) = if let Some(k) = &kit {
                    (k.width, k.height)
                } else {
                    let (w, h) = prep::pdf_first_page_dims_pt(&path)
                        .ok_or_else(|| Failure("read_chunk_pdf_failed", id.into()))?;
                    (w * 72. / 72.27, h * 72. / 72.27)
                };
                parts.push(pdf::PartSpec::Blanks {
                    count: start - pos - 1,
                    width,
                    height,
                });
            }
            pos = start + pages - 1;
            parts.push(pdf::PartSpec::Pages {
                path: path_str(&path),
                start_idx: 0,
                end_idx: pages,
                abs_start: start,
                fmeta: if stamp {
                    Some(
                        kit::fmeta(&root.join("wrapper.fmeta"))
                            .ok_or_else(|| Failure("chunk_pages_unreadable", id.into()))?,
                    )
                } else {
                    None
                },
            });
            items.push(synctex::SynctexItem {
                slim: path_str(&root.join("wrapper.synctex.slim")),
                offset: start as i64 - 1,
                chunk_line: line,
            });
        }
        let rows:Vec<_>=d.chunks.iter().enumerate().map(|(i,c)|json!({"id":c.id,"hash":keys[i],"built":keys[i],"xref":refs[i],"pages":counts[i],"start":starts[i],"base_page":base[i],"chapter":c.chapter,"part":c.part,"counters":c.counters,"marks":hash(c.inject(1).split(r"\ifcsname CTEX").nth(1).unwrap_or(""))})).collect();
        let cache = json!({"ver":4,"front":front,"chunks":rows,"decoupled":stamp,"front_hash":t.key(&d,false),"front_struct_hash":t.key(&d,true),"images":img,"ts":now()});
        let (kit_pdf, kit_info) = kit.map(|k| (k.pdf, k.info)).unwrap_or_default();
        let tmp_pdf = dir.join(".build/_floria_main.pdf");
        let tmp_sync = dir.join(".build/_floria_main.synctex.gz");
        let ps = pdf::PdfSpec {
            out: path_str(&tmp_pdf),
            kit_pdf,
            kit_info,
            parts,
            outline: t.outline,
            toc_pages: t.pages,
            label_pages: agg.label_pages,
        };
        let ss = synctex::SynctexSpec {
            out: path_str(&tmp_sync),
            items,
        };
        let merge_start = Instant::now();
        let (pdf, sync) = rayon::join(|| pdf::run(&ps), || synctex::run(&ss));
        let total = pdf.map_err(|s| Failure("merge_pdf_failed", s))?;
        sync.map_err(|s| Failure("synctex_merge_failed", s))?;
        let publish = Instant::now();
        if total != pos || total == 0 {
            return Err(Failure("merge_pdf_failed", "合并页数不一致".into()));
        }
        if src != source(dir, &fs::read(dir.join("main.tex"))?).0 {
            return Err(Failure(
                "source_changed",
                "编译期间源文件发生变化，请重新编译".into(),
            ));
        }
        commit(dir, &tmp_pdf, &tmp_sync).map_err(|e| Failure("commit_failed", e.to_string()))?;
        atom(dir.join(CACHE), cache.to_string())?;
        for &(id, ..) in &all {
            let _ = fs::remove_file(out(dir, id).join(".dirty"));
        }
        atom(dir.join(LAST),json!({"src":src,"pages":total,"pdf_size":size(&pdf_path),"pdf_mtime_ns":ns(&pdf_path),"synctex_mtime_ns":ns(&sync_path),"ts":now()}).to_string())?;
        let reused = d
            .chunks
            .iter()
            .enumerate()
            .filter(|(i, _)| !rebuilt.contains(i))
            .map(|(_, c)| c.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let offsets = d
            .chunks
            .iter()
            .zip(&starts)
            .map(|(c, p)| format!("{}={p}", c.id))
            .collect::<Vec<_>>()
            .join(" / ");
        self.log += &format!(
            "[编译链] {}（{n} 块，重编 {} 块，前置页 {front} 页）\n[编译链] 未变块复用缓存：{reused}\n[编译链] Rust 合并，书签 {bookmarks} 项\n[编译链] 各块起始页：{offsets}",
            if stamp {
                "页码解耦并行"
            } else {
                "自动分章并行"
            },
            rebuilt.len()
        );
        for t in &self.timings {
            self.log += &format!(
                "\n[编译计时] {} XeLaTeX {:.2}s，PDF {:.2}s，{} 遍",
                t["cid"],
                t["xelatex_ms"].as_f64().unwrap_or(0.) / 1000.,
                t["xdvipdfmx_ms"].as_f64().unwrap_or(0.) / 1000.,
                t["passes"]
            );
        }
        if let Some(w) = warm_prefix {
            crate::warm::schedule(dir, self.tools, &w);
        }
        Ok(
            json!({"pages":total,"by":"chapter","chunks":{"total":n,"rebuilt":rebuilt.len(),"reused":n-rebuilt.len()},"phases":{"chunks":merge_start.duration_since(t0).as_secs_f64(),"pdf_merge":publish.duration_since(merge_start).as_secs_f64(),"synctex":0,"commit":seconds(publish)}}),
        )
    }
}
