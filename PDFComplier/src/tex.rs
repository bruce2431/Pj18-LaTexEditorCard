use crate::{
    document::{clean, group},
    plan::commented,
    runner::{self, ChunkJob},
    util::*,
};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    thread,
};

static USED: Mutex<usize> = Mutex::new(0);
static READY: Condvar = Condvar::new();
pub struct Permit(pub usize);
impl Drop for Permit {
    fn drop(&mut self) {
        *USED.lock().unwrap() -= self.0;
        READY.notify_all();
    }
}
fn positive(name: &str, default: usize, max: usize) -> usize {
    env::var(name)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
        .clamp(1, max)
}
pub fn capacity() -> usize {
    positive(
        "FLORIA_MAX_WORKERS",
        thread::available_parallelism()
            .map_or(4, usize::from)
            .saturating_sub(1)
            .clamp(1, 16),
        64,
    )
}
pub fn reserve(want: usize) -> Permit {
    let cap = capacity();
    let mut used = READY
        .wait_while(USED.lock().unwrap(), |n| *n >= cap)
        .unwrap();
    let count = memory_limit(want.max(1).min(cap - *used)).max(1);
    *used += count;
    Permit(count)
}
pub fn preload_limit(want: usize) -> usize {
    let used = *USED.lock().unwrap();
    memory_limit(want.min(capacity().saturating_sub(used.max(1))))
}
fn memory_limit(mut count: usize) -> usize {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(info: *mut u64) -> i32;
        }
        // MEMORYSTATUSEX: size and load (DWORD), followed by seven DWORDLONGs.
        let mut info = [64u64, 0, 0, 0, 0, 0, 0, 0];
        if unsafe { GlobalMemoryStatusEx(info.as_mut_ptr()) } != 0 {
            let available = (info[2] >> 20).saturating_sub(512) as usize;
            count = count.min(available / positive("FLORIA_WORKER_MIB", 768, 65536));
        }
    }
    count
}
#[derive(Clone)]
pub struct Tools {
    pub xe: String,
    pub xdv: String,
    pub mik: bool,
}
impl Tools {
    pub fn locate(root: &Path) -> Option<Self> {
        let exe = env::current_exe().ok()?;
        let mut dirs: Vec<PathBuf> = env::var_os("FLORIA_TEX_BIN")
            .map(PathBuf::from)
            .into_iter()
            .collect();
        for base in [
            exe.parent()?.join("tex"),
            root.join(".claude/preview/pdf/backend/tex"),
            root.join("tex"),
        ] {
            dirs.extend([
                base.join("texmfs/install/miktex/bin/x64"),
                base.join("texmfs/install/miktex/bin"),
                base.join("bin"),
                base,
            ]);
        }
        dirs.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        for dir in dirs {
            let xe = dir.join(format!("xelatex{}", env::consts::EXE_SUFFIX));
            let xdv = dir.join(format!("xdvipdfmx{}", env::consts::EXE_SUFFIX));
            if dir.is_absolute() && xe.is_file() && xdv.is_file() {
                return Some(Self {
                    mik: path_str(&xe).to_lowercase().contains("miktex"),
                    xe: path_str(&xe),
                    xdv: path_str(&xdv),
                });
            }
        }
        None
    }
    pub fn cmd(
        &self,
        program: &str,
        args: &[&str],
        dir: &Path,
        timeout: u64,
    ) -> Result<String, String> {
        let (code, log) =
            runner::run_cmd_with_timeout(program, args, dir, &HashMap::new(), timeout);
        if code == 0 { Ok(log) } else { Err(log) }
    }
    pub fn helper(&self, dir: &Path, relative: &str, name: &str, text: &str) -> Result<(), String> {
        let _permit = reserve(1);
        let base = format!("{relative}/{name}");
        fs::create_dir_all(dir.join(relative))
            .and_then(|_| atom(dir.join(format!("{base}.tex")), text))
            .map_err(|e| e.to_string())?;
        let out = format!("-output-directory={relative}");
        let tex = format!("{base}.tex");
        let mut args = vec![
            "-no-pdf",
            "-interaction=nonstopmode",
            "-halt-on-error",
            &out,
            &tex,
        ];
        if self.mik {
            args.insert(0, "--disable-installer");
        }
        self.cmd(&self.xe, &args, dir, 120)?;
        self.cmd(
            &self.xdv,
            &[
                "-E",
                "-z",
                "1",
                "-o",
                &format!("{base}.pdf"),
                &format!("{base}.xdv"),
            ],
            dir,
            120,
        )?;
        Ok(())
    }
    pub fn batch(
        &self,
        dir: &Path,
        jobs: Vec<ChunkJob>,
    ) -> Result<Vec<runner::ChunkRunResult>, String> {
        if jobs.is_empty() {
            return Ok(vec![]);
        }
        let budget = reserve(jobs.len());
        let spec = runner::BatchSpec {
            book_dir: path_str(dir),
            xelatex: self.xe.clone(),
            xdvipdfmx: self.xdv.clone(),
            is_miktex: self.mik,
            max_parallel: budget.0,
            timeout_secs: 420,
            stream_events: false,
            env: HashMap::new(),
            jobs,
        };
        let mut results = runner::run(&spec)?.results;
        let race=results.iter().any(|r|!r.ok && re!(r"(?i)cannot find the format file|memory dump file could not be found|i'm stymied|initexmf|permission denied.*\.fmt").is_match(&r.out));
        if self.mik && race && spec.jobs.len() > 1 {
            static FORMAT: Mutex<()> = Mutex::new(());
            let _lock = FORMAT.lock().unwrap();
            let mk = Path::new(&self.xe).with_file_name("miktex.exe");
            self.cmd(
                &path_str(&mk),
                &[
                    "--disable-installer",
                    "formats",
                    "build",
                    "xelatex",
                    "--engine",
                    "xetex",
                ],
                dir,
                180,
            )?;
            let mut retry = runner::BatchSpec {
                max_parallel: 1,
                ..spec
            };
            retry
                .jobs
                .retain(|j| results.iter().any(|r| !r.ok && r.cid == j.cid));
            results.retain(|r| r.ok);
            results.extend(runner::run(&retry)?.results);
        }
        Ok(results)
    }
}
pub fn strip_packages(pre: &str, remove: &[&str]) -> String {
    re!(r"\\usepackage\s*(\[[^\]]*\])?\s*\{([^{}]*)\}")
        .replace_all(pre, |m: &regex::Captures| {
            let pkgs: Vec<_> = m[2]
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .collect();
            let kept: Vec<_> = pkgs
                .iter()
                .filter(|p| !remove.contains(p))
                .copied()
                .collect();
            if kept.len() == pkgs.len() || commented(pre, m.get(0).unwrap().start()) {
                return m[0].to_owned();
            }
            if kept.is_empty() {
                String::new()
            } else {
                format!(
                    r"\usepackage{}{{{}}}",
                    m.get(1).map_or("", |m| m.as_str()),
                    kept.join(",")
                )
            }
        })
        .into_owned()
}
fn strip_cmd(pre: &str, name: &str, n: usize) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for (i, _) in pre.match_indices(name) {
        if i < pos || commented(pre, i) {
            continue;
        }
        if let Some(end) = (0..n).try_fold(i + name.len(), |p, _| group(pre, p).map(|(_, e)| e)) {
            out += &pre[pos..i];
            pos = end;
        }
    }
    out + &pre[pos..]
}
pub fn stripped(pre: &str, used: &str, kit: bool) -> String {
    let t = clean(used);
    let p = clean(pre);
    let combined = format!("{t}\n{p}");
    let mut remove = vec![];
    let mut cmds = vec![];
    let mut extra = String::new();
    let chem = !kit
        && (re!(r"\\(?:chemfig|schemestart|chemname|lewis|chemmove|polymerdelim)\b").is_match(&t)
            || re!(r"\\(?:new|renew)command[^\n]*\\chemfig\b").is_match(&p));
    let cd = t.contains("tikzcd");
    let plots = re!(r"\\begin\{axis\}|\\pgfplot|\\addplot\b").is_match(&t);
    if !chem {
        remove.push("chemfig");
        cmds.extend([(r"\setchemfig", 1), (r"\definesubmol", 2)]);
        if re!(r"\\(?:setchemfig|definesubmol)").is_match(&t) {
            extra += "\n\\providecommand{\\setchemfig}[1]{}\\providecommand{\\definesubmol}[2]{}";
        }
    }
    if !re!(r"\\(?:ce|pu)\b").is_match(&t)
        && !re!(r"\\(?:new|renew)command[^\n]*\\ce\b").is_match(&p)
    {
        remove.extend(["mhchem", "chemformula"]);
    }
    if !cd {
        remove.push("tikz-cd")
    }
    if !plots {
        remove.push("pgfplots");
        cmds.push((r"\pgfplotsset", 1))
    }
    if !chem&&!cd&&!plots&&!re!(r"tcolorbox|mdframed|forest|circuitikz|smartdiagram|\\(?:new|renew)(?:command|environment)[^\n]*(?:tikzpicture|\\tikz\b)").is_match(&p)
        &&!re!(r"tikzpicture|\\tikz(?:set)?\b|\\usetikzlibrary\b|\\draw\b|\\node\b|\\pgf").is_match(&t){
        remove.push("tikz");cmds.extend([(r"\usetikzlibrary",1),(r"\tikzset",1)]);
        if !kit&&p.contains("tikz"){
            if !p.contains("xcolor")&&re!(r"\\(?:definecolor|color|textcolor|colorbox|fcolorbox|pagecolor)\b").is_match(&combined){extra+="\n\\usepackage{xcolor}";}
            if !p.contains("graphicx")&&re!(r"\\(?:includegraphics|scalebox|resizebox|rotatebox)\b").is_match(&combined){extra+="\n\\usepackage{graphicx}";}
        }
    }
    if !t.contains("longtable") {
        remove.push("longtable")
    }
    if kit
        || !re!(r"tabularx|\\arraybackslash\b|\\extrarowheight\b|\\newcolumntype\b|>\{|<\{")
            .is_match(&combined)
    {
        remove.push("tabularx")
    }
    if kit
        || !re!(r"subfigure|subtable|\\subcaption\b|\\captionsetup\b|\\captionof\b")
            .is_match(&combined)
    {
        remove.push("subcaption")
    }
    if !re!(r"\\(?:toprule|midrule|bottomrule|cmidrule|addlinespace)\b").is_match(&t) {
        remove.push("booktabs")
    }
    if !re!(r"\[H\]|\\(?:floatstyle|newfloat|restylefloat|floatplacement)\b").is_match(&t) {
        remove.push("float")
    }
    if kit {
        remove.push("hyperref")
    }
    let mut s = strip_packages(pre, &remove);
    for (name, n) in cmds {
        s = strip_cmd(&s, name, n)
    }
    s + &extra
}
fn definitions(t: &str, images: &HashMap<String, [f64; 3]>) -> String {
    let mut s = String::from(
        r"\makeatletter
\DeclareRobustCommand{\FloriaPdf}[4]{\ifvmode\leavevmode\fi\hbox{\lower#1\hbox{\setbox0=\hbox{\special{pdf:image (#4)}}\dp0=0pt\ht0=#3\wd0=#2\box0}}}
\AddToHook{begindocument/before}{\ifcsname Gread@@xetex\endcsname\def\Gread@@xetex#1{\Gread@@xetex@aux#1}\fi}
",
    );
    let mut seen = HashSet::new();
    for c in re!(r"\\includegraphics(?:\s*\[[^\]]*\])?\s*\{([^{}]+)\}").captures_iter(t) {
        let raw = c[1].trim();
        let name = raw.strip_prefix("image/").unwrap_or(raw);
        if name.is_empty() || name.contains(['%', '\\', '/', '#', '~', '^', '$']) {
            continue;
        }
        for ext in ["", ".pdf", ".png", ".jpg", ".jpeg", ".bmp", ".gif"] {
            let k = format!("{name}{ext}");
            let Some(&[w, h, pdf]) = images.get(&k) else {
                continue;
            };
            if !seen.insert(k.clone()) {
                break;
            }
            for tail in if pdf == 0. {
                vec![""]
            } else {
                vec!["", ":cropbox"]
            } {
                s += &format!(
                    "\\expandafter\\def\\csname image/{k} width{tail}\\endcsname{{{w:.5}pt}}\\expandafter\\def\\csname image/{k} height{tail}\\endcsname{{{h:.5}pt}}\n"
                );
            }
            break;
        }
    }
    s + "\\makeatother\n"
}
pub struct Wrapper<'a> {
    pub dir: &'a Path,
    pub pre: &'a str,
    pub images: &'a HashMap<String, [f64; 3]>,
    pub stamp: bool,
}
impl Wrapper<'_> {
    pub fn job(
        &self,
        id: &str,
        text: &str,
        inject: &str,
        toc: Option<String>,
    ) -> Result<ChunkJob, String> {
        let path = format!(".build/floria/chunks/{id}.tex");
        let file = self.dir.join(&path);
        if read(&file) != text || !file.exists() {
            atom(&file, text).map_err(|e| e.to_string())?;
        }
        let used = format!("{text}\n{}", toc.as_deref().unwrap_or(""));
        let defs = definitions(&used, self.images);
        let pre = stripped(self.pre, &used, false);
        let xr = if re!(
            r"\\(?:ref|pageref|autoref|eqref|cref|Cref|vref|vpageref|cpageref|nameref|hyperref)\b"
        )
        .is_match(&used)
        {
            "\\IfFileExists{.build/floria/agg/main.aux}{\\usepackage{xr-hyper}\\externaldocument{.build/floria/agg/main}}{}\n"
        } else {
            ""
        };
        let opener = if toc.is_some() {
            ""
        } else {
            "\\makeatletter\\setbox\\z@\\vbox{\\@starttoc{toc}}\\makeatother\n"
        };
        let hook = if self.stamp {
            include_str!("../templates/hook.inc")
        } else {
            ""
        };
        let wrap = |s: &str| {
            format!(
                "{s}\n{defs}{xr}{hook}\n\\begin{{document}}\n\\AddToHook{{begindocument/end}}{{{inject}}}\n{opener}\\input{{{path}}}\n\\end{{document}}\n"
            )
        };
        let page_refs = !self.stamp
            && re!(r"\\(?:pageref|cpageref|vref|vpageref|nameref)\s*\*?\s*\{").is_match(text);
        let refs = (!page_refs).then(|| {
            re!(r"\\(?:ref|autoref|eqref|cref|Cref)\s*\*?\s*\{([^{}]*)\}")
                .captures_iter(text)
                .map(|c| c[1].trim().to_owned())
                .collect()
        });
        Ok(ChunkJob {
            cid: id.into(),
            wrapper_stripped: wrap(&pre),
            wrapper_full: (pre != self.pre).then(|| wrap(self.pre)),
            toc_seed: toc,
            single_pass: false,
            ignore_abspage: ![text, self.pre]
                .iter()
                .any(|s| s.contains("LastPage") || s.contains("lastpage")),
            decoupled: self.stamp,
            page_refs,
            ref_names: refs,
            counter_deltas: HashMap::new(),
        })
    }
}
