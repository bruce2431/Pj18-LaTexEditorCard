//! A single-use XeLaTeX process can wait after loading packages. No document content,
//! reference file, page state or previous PDF is primed. Each job still ends its own TeX run.
use crate::{
    document, runner,
    tex::{self, Tools},
    util::*,
};
use serde_json::Value;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, Once,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(900);
struct Spare {
    dir: PathBuf,
    relative: String,
    prefix: String,
    xe: String,
    child: Child,
    start: Instant,
}
impl Drop for Spare {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        let _ = fs::remove_dir_all(self.dir.join(&self.relative));
    }
}
static POOL: Mutex<Vec<Spare>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
static TIMER: Once = Once::new();
fn prefix(w: &str) -> Option<&str> {
    let (s, _) = w.split_once("\\makeatletter\n\\DeclareRobustCommand{\\FloriaPdf}")?;
    // Prime only standard class/package declarations. User macros and the body stay
    // in the continuation, including commands which read auxiliary files or the clock.
    let decl = re!(
        r"^(?:\\documentclass|\\usepackage)\s*(?:\[[a-zA-Z0-9.,= \-]*\])?\s*\{([a-zA-Z0-9, \-]+)\}"
    );
    let mut pos = 0;
    let mut class = false;
    for line in s.split_inclusive('\n') {
        if line.contains("^^") {
            return None;
        }
        let mut rest = line.trim();
        while !rest.is_empty() && !rest.starts_with('%') {
            let Some(c) = decl.captures(rest) else {
                return class.then_some(&s[..pos]);
            };
            if !class {
                if !rest.starts_with(r"\documentclass")
                    || !matches!(
                        &c[1],
                        "ctexbook" | "book" | "ctexrep" | "report" | "ctexart" | "article"
                    )
                {
                    return None;
                }
                class = true;
            } else if !rest.starts_with(r"\usepackage")
                || !c[1].split(',').all(|p| {
                    matches!(
                        p.trim(),
                        "geometry"
                            | "amsmath"
                            | "amssymb"
                            | "amsthm"
                            | "bm"
                            | "graphicx"
                            | "hyperref"
                            | "subcaption"
                            | "booktabs"
                            | "array"
                            | "float"
                            | "multicol"
                            | "tabularx"
                            | "longtable"
                            | "wrapfig"
                            | "needspace"
                            | "xcolor"
                            | "tikz"
                            | "tikz-cd"
                            | "mhchem"
                            | "chemfig"
                    )
                })
            {
                return (pos > 0).then_some(&s[..pos]);
            }
            rest = rest[c.get(0)?.end()..].trim();
        }
        pos += line.len();
    }
    class.then_some(&s[..pos])
}
pub fn on_open(dir: &Path, tools: &Tools) -> bool {
    if fs::read_dir(dir).map_or(true, |mut entries| {
        entries.any(|e| {
            e.is_ok_and(|e| {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                name != "main.tex"
                    && matches!(
                        name.rsplit('.').next(),
                        Some("sty" | "cls" | "tex" | "cfg" | "def" | "clo" | "fd" | "ltx")
                    )
            })
        })
    }) {
        return false;
    }
    let cache = json(dir.join(crate::compile::CACHE));
    if cache["ver"] != 4 || !dir.join("main.pdf").is_file() {
        return false;
    }
    from_cache(dir, tools, &cache);
    POOL.lock().unwrap().iter().any(|p| p.dir == dir)
}
pub fn from_cache(dir: &Path, tools: &Tools, cache: &Value) {
    // Reconstruct from the source (never execute a cached wrapper as a command).
    let Some(rows) = cache["chunks"].as_array() else {
        return;
    };
    let Some(c) = rows
        .iter()
        .filter_map(|v| {
            let id = v["id"].as_str()?;
            if !re!(r"^ch\d+(?:_\d+)?$").is_match(id) {
                return None;
            }
            Some((ns(out(dir, id).join("chapter.pdf")), id))
        })
        .max()
    else {
        return;
    };
    let Ok(d) = document::split(&read(dir.join("main.tex"))) else {
        return;
    };
    if let Some(chunk) = d.chunks.iter().find(|v| v.id == c.1) {
        let s = tex::stripped(&d.pre, &chunk.text, false);
        schedule(
            dir,
            tools,
            &format!("{s}\n\\makeatletter\n\\DeclareRobustCommand{{\\FloriaPdf}}"),
        );
    }
}
pub fn schedule(dir: &Path, tools: &Tools, wrapper: &str) {
    let Some(pre) = prefix(wrapper) else { return };
    let cap = tex::preload_limit(
        std::env::var("FLORIA_PRELOAD")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .min(3),
    );
    if cap == 0 {
        return;
    }
    TIMER.call_once(|| {
        thread::spawn(|| {
            loop {
                thread::sleep(Duration::from_secs(10));
                POOL.lock().unwrap().retain_mut(|s| {
                    s.start.elapsed() < TTL && matches!(s.child.try_wait(), Ok(None))
                });
            }
        });
    });
    let mut pool = POOL.lock().unwrap();
    pool.retain_mut(|s| {
        s.dir == dir
            && s.prefix == pre
            && s.xe == tools.xe
            && s.start.elapsed() < TTL
            && matches!(s.child.try_wait(), Ok(None))
    });
    if pool.is_empty() {
        reap_orphans(dir);
    }
    while pool.len() < cap {
        match spawn(dir, &tools.xe, tools.mik, pre) {
            Ok(s) => pool.push(s),
            Err(e) => {
                eprintln!("预加载未启动 {e}");
                break;
            }
        }
    }
}
// A gateway may terminate an idle backend without running Drop. Only remove known
// scratch files from dead owners. Never recurse into a directory found on disk.
fn reap_orphans(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir.join(".build/floria")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(c) = re!(r"^warm_(\d+)_\d+_\d+$").captures(&name) else {
            continue;
        };
        let p = entry.path();
        if !crate::books::regular(&p) || !c[1].parse().is_ok_and(crate::service::dead) {
            continue;
        }
        for file in [
            "warm.tex",
            "ready.flag",
            "wrapper.log",
            "wrapper.synctex(busy)",
            "wrapper.synctex.gz",
            "wrapper.aux",
            "wrapper.out",
            "wrapper.toc",
            "wrapper.xdv",
            "wrapper.fmeta",
            "resume.tex",
        ] {
            let _ = fs::remove_file(p.join(file));
        }
        let _ = fs::remove_dir(p);
    }
}
fn spawn(dir: &Path, xe: &str, mik: bool, pre: &str) -> io::Result<Spare> {
    let relative = format!(
        ".build/floria/warm_{}_{}_{}",
        std::process::id(),
        (now() * 1000.) as u64,
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let tmp = dir.join(&relative);
    fs::create_dir(&tmp)?;
    let gate = format!(
        "{pre}\n\\newwrite\\floriaReady\n\\immediate\\openout\\floriaReady=ready.flag\n\\immediate\\write\\floriaReady{{1}}\n\\immediate\\closeout\\floriaReady\n\\read-1 to\\floriaWait\n\\nonstopmode\n\\input{{{relative}/resume.tex}}\n"
    );
    fs::write(tmp.join("warm.tex"), gate)?;
    let mut command = Command::new(xe);
    if mik {
        command.arg("--disable-installer");
    }
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let child = command
        .current_dir(dir)
        .args([
            "-no-pdf",
            "-synctex=1",
            "-interaction=errorstopmode",
            "-halt-on-error",
            "-file-line-error",
            "-jobname=wrapper",
        ])
        .arg(format!("-output-directory={relative}"))
        .arg(format!("{relative}/warm.tex"))
        .env_remove("LANG")
        .env_remove("LC_ALL")
        .env_remove("LC_CTYPE")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(Spare {
        dir: dir.into(),
        relative,
        prefix: pre.into(),
        xe: xe.into(),
        child,
        start: Instant::now(),
    })
}
pub fn resume(
    spec: &runner::BatchSpec,
    job: &runner::ChunkJob,
    outdir: &Path,
    ready: &mut bool,
) -> bool {
    if !spec.env.is_empty() {
        return false;
    }
    let Some(pre) = prefix(&job.wrapper_stripped) else {
        return false;
    };
    let mut spare = {
        let mut pool = POOL.lock().unwrap();
        let Some((i, s)) = pool
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.dir == Path::new(&spec.book_dir)
                    && s.prefix == pre
                    && s.xe == spec.xelatex
                    && s.start.elapsed() < TTL
            })
            .min_by_key(|(_, s)| !s.dir.join(&s.relative).join("ready.flag").is_file())
        else {
            return false;
        };
        *ready = size(s.dir.join(&s.relative).join("ready.flag")) > 0;
        pool.remove(i)
    };
    if *ready && spec.jobs.len() <= 2 {
        // Refill during the current TeX/PDF pass so short editing intervals can overlap loading.
        schedule(
            &spare.dir,
            &Tools {
                xe: spec.xelatex.clone(),
                xdv: spec.xdvipdfmx.clone(),
                mik: spec.is_miktex,
            },
            &job.wrapper_stripped,
        );
    }
    let mut run = || -> io::Result<bool> {
        let temp = spare.dir.join(&spare.relative);
        for ext in ["aux", "out", "toc"] {
            let name = format!("wrapper.{ext}");
            if outdir.join(&name).is_file() {
                fs::copy(outdir.join(&name), temp.join(&name))?;
            }
        }
        fs::write(temp.join("resume.tex"), &job.wrapper_stripped[pre.len()..])?;
        let mut pipe = spare.child.stdin.take().unwrap();
        writeln!(pipe, "1")?;
        drop(pipe);
        let start = Instant::now();
        loop {
            if let Some(s) = spare.child.try_wait()? {
                if !s.success() {
                    return Ok(false);
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(spec.timeout_secs) {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(5));
        }
        for ext in ["xdv", "synctex.gz", "log", "aux", "out", "toc", "fmeta"] {
            let name = format!("wrapper.{ext}");
            if temp.join(&name).is_file() {
                fs::rename(temp.join(&name), outdir.join(name))?;
            } else if !matches!(ext, "out" | "fmeta") || ext == "fmeta" && job.decoupled {
                return Ok(false);
            }
        }
        Ok(true)
    };
    run().unwrap_or(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_body_or_custom_commands_in_preload() {
        let decl = "\\documentclass{article}\n\\usepackage{amsmath}\n";
        let end = "\\makeatletter\n\\DeclareRobustCommand{\\FloriaPdf}";
        assert_eq!(prefix(&format!("{decl}\\input{{data}}\n{end}")), Some(decl));
        assert!(prefix(&format!("\\input{{data}}\n{decl}{end}")).is_none());
        assert!(prefix(&format!("\\documentclass{{custom}}\n{end}")).is_none());
        assert!(prefix(&format!("{decl}% ^^M\n{end}")).is_none());
    }
}
