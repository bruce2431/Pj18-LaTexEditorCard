//! Run with build.ps1 -Offline -Integration. Never compile a working manuscript here.
use crate::{
    books, compile, lookup,
    service::{Service, records},
    util::*,
};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let parent = std::env::temp_dir();
        let dir = parent.join(format!(
            "pdf-edit-{}-{}",
            std::process::id(),
            (now() * 1000.) as u64
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn invalid_input_wont_write_outputs() {
    let temp = Scratch::new();
    assert_eq!(books::create(&temp.0, "../x")["ok"], false);
    assert_eq!(books::create(&temp.0, "中文")["ok"], true);
    let dir = temp.0.join("中文");
    fs::write(dir.join("main.tex"), r"\begin{document}\appendix").unwrap();
    let svc = Service::new(temp.0.clone(), false);
    let r = svc.request("中文", false, Some(5.0));
    let expected = if svc.tools.is_some() {
        "has_appendix"
    } else {
        "no_toolchain"
    };
    assert_eq!(r["reason_code"], expected);
    assert_eq!(records(&dir, false, 1)[0]["reason_code"], expected);
    assert!(!dir.join("main.pdf").exists());
    assert!(!dir.join(".build/.main.lock").exists());
    assert_eq!(svc.snapshot()["status"], "idle");
}
#[test]
#[ignore = "requires XeLaTeX, xdvipdfmx, ctex and Chinese fonts"]
fn real_tex_incremental() {
    let temp = Scratch::new();
    let book = "回归";
    let dir = temp.0.join(book);
    fs::create_dir(&dir).unwrap();
    let source = r"\documentclass[UTF8]{ctexbook}
\usepackage[a4paper,margin=2.5cm]{geometry}
\usepackage{hyperref}
\begin{document}
\tableofcontents
\chapter{甲}\label{a}
正文，见第\ref{b}章，第\pageref{b}页。
\chapter{乙}\label{b}
原文
\end{document}
";
    let path = dir.join("main.tex");
    fs::write(&path, source).unwrap();
    let svc = Service::new(temp.0.clone(), false);
    let r = svc.request(book, false, Some(0.001));
    assert_eq!(r["timed_out"], true);
    assert_eq!(svc.request(book, true, None)["busy"], true);
    let start = Instant::now();
    while svc.snapshot()["status"] == "busy" {
        assert!(start.elapsed() < Duration::from_secs(300));
        thread::sleep(Duration::from_millis(50));
    }
    let r = &records(&dir, false, 1)[0];
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["pages"], 5);
    assert_eq!(r["mtime"], ms(dir.join("main.pdf")));
    assert_eq!(json(dir.join(compile::CACHE))["decoupled"], true);
    assert_eq!(lookup::lookup(&dir, "main.tex", 1, 100., 200.)["line"], 5);
    assert_eq!(svc.request(book, false, None)["noop"], true);
    fs::write(&path, source.replace("原文", "新内容")).unwrap();
    let r = svc.request(book, false, Some(180.));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["chunks"]["rebuilt"], 1);
    let read_pair =
        |base: &Path| ["main.pdf", "main.synctex.gz"].map(|p| fs::read(base.join(p)).unwrap());
    let good = read_pair(&dir);
    fs::write(&path, source.replace("原文", r"\notARealControlSequence")).unwrap();
    let r = svc.request(book, false, Some(180.));
    assert_eq!(r["reason_code"], "chunk_compile_failed");
    assert!(read_pair(&dir) == good);
    assert!(!dir.join(".build/.main.lock").exists());
}
