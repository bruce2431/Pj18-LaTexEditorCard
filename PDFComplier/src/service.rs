//! Shared compile admission and persistent history for the PDF and log cards.
use crate::{
    compile::{Build, Failure},
    tex::Tools,
    util::*,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
const HISTORY: &str = ".build/compile-history.jsonl";
static LEDGER: Mutex<()> = Mutex::new(());

fn append(dir: &Path, record: &Value) -> io::Result<()> {
    let data = format!("{record}\n");
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join(HISTORY))?
        .write_all(data.as_bytes())
}
pub fn records(dir: &Path, reconcile: bool, limit: usize) -> Vec<Value> {
    let _guard = LEDGER.lock().unwrap();
    let mut list: Vec<Value> = read(dir.join(HISTORY))
        .lines()
        .rev()
        .filter_map(|l| {
            serde_json::from_str::<Value>(l)
                .ok()
                .filter(Value::is_object)
        })
        .take(limit)
        .collect();
    if reconcile && !dir.join(".build/.main.lock").exists() {
        let mt = ["main.pdf", ".build/main.log", ".build/main.fdb_latexmk"]
            .iter()
            .map(|p| ms(dir.join(p)))
            .max()
            .unwrap() as f64
            / 1000.;
        if mt > list.first().and_then(|v| v["ts"].as_f64()).unwrap_or(0.) + 1. {
            let log = read(dir.join(".build/main.log"));
            let ok = log.is_empty()
                || ((log.contains("Output written on") || log.contains("[编译链]"))
                    && !log.contains("Fatal error occurred")
                    && !log.contains("Emergency stop"));
            let pages = re!(r"Output written on [^\n(]*\((\d+)\s+pages?")
                .captures(&log)
                .and_then(|c| c[1].parse::<usize>().ok());
            let rec = json!({"ts":mt,"ok":ok,"elapsed":null,"pages":pages,"by":"disk","mode":"unknown","fast":null,"error":"","log":"（由磁盘产物回溯的编译记录）"});
            if fs::create_dir_all(dir.join(".build"))
                .and_then(|_| append(dir, &rec))
                .is_ok()
            {
                list.insert(0, rec);
                list.truncate(limit);
            }
        }
    }
    for r in &mut list {
        if r.get("mode").is_none() {
            r["mode"] = json!(if r["by"] == "chapter" || r["fast"] == true {
                "fast"
            } else if r["fast"] == false {
                "full"
            } else {
                "unknown"
            });
        }
        if r.get("fast").is_none() {
            r["fast"] = json!(r["mode"] == "fast");
        }
        for k in ["reason", "phases", "chunks", "reason_code"] {
            if r.get(k).is_none() {
                r[k] = Value::Null;
            }
        }
    }
    list
}

#[cfg(windows)]
pub(crate) fn dead(pid: u32) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn WaitForSingleObject(h: isize, ms: u32) -> u32;
    }
    // Query synchronization state only. Access denied does not imply the owner is dead.
    unsafe {
        let h = OpenProcess(0x100000, 0, pid);
        if h == 0 {
            return io::Error::last_os_error().raw_os_error() == Some(87);
        }
        let exited = WaitForSingleObject(h, 0) == 0;
        CloseHandle(h);
        exited
    }
}
#[cfg(not(windows))]
pub(crate) fn dead(_: u32) -> bool {
    false
}
struct Lock {
    path: PathBuf,
    owner: Value,
}
impl Lock {
    fn acquire(dir: &Path) -> io::Result<Self> {
        let path = dir.join(".build/.main.lock");
        fs::create_dir_all(path.parent().unwrap())?;
        let start = Instant::now();
        loop {
            match fs::File::create_new(&path) {
                Ok(mut f) => {
                    let owner = json!({"pid":std::process::id(),"by":"page","ts":now(),"token":hash(format!("{}:{:?}",std::process::id(),std::time::SystemTime::now()))});
                    f.write_all(owner.to_string().as_bytes())?;
                    return Ok(Self { path, owner });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let age = now() - ms(&path) as f64 / 1000.;
                    if age > 0.5 {
                        let cur = json(&path);
                        let pid = cur["pid"].as_u64().or_else(|| cur.as_u64());
                        if pid.map_or(age > 900., |p| dead(p as u32))
                            && cur == json(&path)
                            && fs::remove_file(&path).is_ok()
                        {
                            continue;
                        }
                    }
                    if start.elapsed().as_secs() >= 30 {
                        return Err(io::Error::new(
                            io::ErrorKind::WouldBlock,
                            "另一个编译正在进行，已等待 30 秒",
                        ));
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                Err(e) => return Err(e),
            }
        }
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        if json(&self.path)["token"] == self.owner["token"] {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub struct Service {
    pub root: PathBuf,
    pub tools: Option<Tools>,
    active: Mutex<HashMap<String, Value>>,
    warm: bool,
}
impl Service {
    pub fn new(root: PathBuf, warm: bool) -> Arc<Self> {
        Arc::new(Self {
            tools: Tools::locate(&root),
            root,
            active: Mutex::default(),
            warm,
        })
    }
    pub fn snapshot(&self) -> Value {
        let jobs = self.active.lock().unwrap();
        let mut books = json!({});
        for (name, r) in jobs.iter() {
            books[name] = r.clone();
            books[name]["elapsed"] = json!(now() - r["started_at"].as_f64().unwrap_or(0.));
        }
        let mut state = json!({"status":"idle","book":null,"phase":"","started_at":null,"elapsed":null,"lock_owner":null});
        if let Some((name, _)) = jobs
            .iter()
            .min_by_key(|(_, v)| (v["started_at"].as_f64().unwrap_or(0.) * 1000.) as u64)
        {
            state = books[name].clone();
            state["status"] = json!("busy");
            state["book"] = json!(name);
        }
        state["books"] = books;
        state
    }
    pub fn request(self: &Arc<Self>, book: &str, async_mode: bool, wait: Option<f64>) -> Value {
        let ts = now();
        {
            let mut jobs = self.active.lock().unwrap();
            if let Some(job) = jobs.get(book) {
                return json!({"ok":false,"busy":true,"accepted":false,"status":"busy",
                    "ts":job["started_at"],"error":"该书正在编译"});
            }
            jobs.insert(
                book.into(),
                json!({"started_at":ts,"phase":"lock","lock_owner":null}),
            );
        }
        let (tx, rx) = mpsc::channel();
        let svc = self.clone();
        let name = book.to_owned();
        let work = move || {
            let res = svc.compile(&name, ts);
            svc.active.lock().unwrap().remove(&name);
            crate::events::finish(&name, &res["record"]);
            let _ = tx.send(res);
        };
        if async_mode || wait.is_some() {
            if let Err(e) = thread::Builder::new().name("compile".into()).spawn(work) {
                self.active.lock().unwrap().remove(book);
                return json!({"ok":false,"error":e.to_string()});
            }
        } else {
            work();
        }
        if let Some(s) = wait {
            return match rx.recv_timeout(Duration::from_secs_f64(s)) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    json!({"ok":false,"status":"timeout","timed_out":true,"timed_out_s":s,"book":book,"reason_code":"timeout","error":"等待编译结果超时，后台编译仍在继续","note":"可用 /api/history 查最终账本"})
                }
                _ => json!({"ok":false,"error":"编译服务异常"}),
            };
        }
        if async_mode {
            return json!({"ok":true,"accepted":true,"async":true,"book":book,"ts":ts});
        }
        let mut result = rx.recv().unwrap_or_default();
        result.as_object_mut().map(|r| r.remove("record"));
        result
    }
    fn compile(&self, name: &str, started_at: f64) -> Value {
        let dir = self.root.join(name);
        let started = Instant::now();
        let lock = Lock::acquire(&dir);
        let lock_time = seconds(started);
        let mut log = String::new();
        let mut timings = vec![];
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let guard = lock.as_ref().map_err(|e| {
                Failure(
                    if e.kind() == io::ErrorKind::WouldBlock {
                        "busy"
                    } else {
                        "build_io"
                    },
                    e.to_string(),
                )
            })?;
            if let Some(r) = self.active.lock().unwrap().get_mut(name) {
                r["phase"] = json!("fast");
                r["lock_owner"] = guard.owner.clone();
            }
            let tools = self.tools.as_ref().ok_or_else(|| {
                Failure("no_toolchain", "未找到同目录的 xelatex 和 xdvipdfmx".into())
            })?;
            let mut build = Build {
                dir: &dir,
                tools,
                timings: vec![],
                log: String::new(),
                warm: self.warm,
            };
            let r = build.run();
            log = build.log;
            timings = build.timings;
            r
        }))
        .unwrap_or_else(|_| Err(Failure("compiler_exception", "编译任务异常终止".into())));
        let ok = result.is_ok();
        let mut rec = match result {
            Ok(v) => v,
            Err(Failure(code, reason)) => {
                let error = format!("编译失败[{code}]：{reason}");
                if log.is_empty() {
                    log = error.clone();
                }
                json!({"reason":reason,"reason_code":code,"by":"page","error":error,"chunks":null,"pages":null,"phases":{}})
            }
        };
        let elapsed = seconds(started);
        if rec["noop"] != true {
            rec["phases"]["total"] = json!(elapsed);
            rec["phases"]["lock"] = json!(lock_time);
            let measured = ["lock", "chunks", "pdf_merge", "commit"]
                .iter()
                .filter_map(|k| rec["phases"][k].as_f64())
                .sum::<f64>();
            rec["phases"]["plan"] = json!((elapsed - measured).max(0.));
        }
        if ok {
            rec["error"] = json!("");
            rec["reason_code"] = Value::Null;
            rec["reason"] = Value::Null;
        }
        rec["started_at"] = json!(started_at);
        rec["ts"] = json!(now());
        rec["ok"] = json!(ok);
        rec["elapsed"] = json!(elapsed);
        rec["mtime"] = json!(if ok { ms(dir.join("main.pdf")) } else { 0 });
        rec["fast"] = json!(true);
        rec["mode"] = json!("fast");
        rec["log"] = json!(&log);
        rec["timings"] = json!(timings);
        if lock.is_ok()
            && let Err(e) = atom(dir.join(".build/main.log"), &log)
        {
            eprintln!("写日志失败 {e}");
        }
        let _guard = LEDGER.lock().unwrap();
        if let Err(e) = append(&dir, &rec) {
            eprintln!("写账本失败 {e}");
            rec["ledger_error"] = json!(e.to_string());
        }
        let mut res = rec.clone();
        if rec["reason_code"] == "busy" {
            res["busy"] = json!(true);
        }
        res["record"] = rec;
        res["time"] = json!(elapsed);
        res["book"] = json!(name);
        res["timed_out"] = json!(false);
        res["status"] = json!(if ok { "ok" } else { "failed" });
        res
    }
}
