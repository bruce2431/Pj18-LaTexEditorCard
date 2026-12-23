use crate::{
    books::*,
    compile, document, lookup,
    service::{self, Service},
    tex,
    util::*,
};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server};

include!(concat!(env!("OUT_DIR"), "/cards.rs"));
const VERSION: &str = env!("CARGO_PKG_VERSION");
fn health(s: &Service, dir: Option<&Path>) -> Value {
    let start = Instant::now();
    let mut checks = vec![
        json!({"id":"native.PDFComplier","status":"ok","detail":format!("PDFComplier {VERSION}"),"hint":"","ms":0}),
    ];
    for name in ["xelatex", "xdvipdfmx"] {
        let t = Instant::now();
        let path = s.tools.as_ref().map(|tools| {
            if name == "xelatex" {
                &tools.xe
            } else {
                &tools.xdv
            }
        });
        let ok = s
            .tools
            .as_ref()
            .zip(path)
            .is_some_and(|(tools, p)| tools.cmd(p, &["--version"], &s.root, 5).is_ok());
        checks.push(json!({"id":format!("tool.{name}"),"status":if ok{"ok"}else{"fail"},"detail":path,"hint":if ok{""}else{"检查 tex 目录或 PATH"},"ms":t.elapsed().as_millis()}));
    }
    if let Some(tools) = &s.tools
        && tools.mik
        && let Some(root) = Path::new(&tools.xe)
            .ancestors()
            .find(|p| p.ends_with("texmfs"))
    {
        let data = root.join("data/miktex");
        let db = [
            "cache/packages/miktex-zzdb1-2.9/mpm.ini",
            "cache/packages/miktex-zzdb3-2.9/package-manifests.ini",
        ]
        .iter()
        .all(|p| size(data.join(p)) >= 4096);
        checks.push(json!({"id":"miktex.db","status":if db{"ok"}else{"warn"},"detail":if db{"包数据库正常"}else{"未找到完整的便携包数据库"},"ms":0,"hint":""}));
        let fmt = size(data.join("data/le/xetex/xelatex.fmt"));
        checks.push(json!({"id":"miktex.fmt","status":if fmt>=1048576{"ok"}else{"warn"},"detail":format!("xelatex.fmt {:.1} MiB",fmt as f64/1048576.),"hint":"","ms":0}));
    }
    if let Some(dir) = dir {
        let cache = json(dir.join(compile::CACHE));
        let count = cache["chunks"].as_array().map_or(0, Vec::len);
        checks.push(json!({"id":"cache.book","status":if count>0{"ok"}else{"warn"},"detail":format!("{count} 个分块"),"hint":"","ms":0}));
        let has = size(dir.join("main.synctex.gz")) > 0;
        checks.push(json!({"id":"synctex.front","status":if has{"ok"}else{"warn"},"detail":if has{"已有 SyncTeX"}else{"尚无 SyncTeX"},"hint":"","ms":0}));
    }
    let level = if checks.iter().any(|v| v["status"] == "fail") {
        "broken"
    } else if checks.iter().any(|v| v["status"] == "warn") {
        "warn"
    } else {
        "ok"
    };
    json!({"ok":level!="broken","level":level,"checks":checks,"ts":now(),"elapsed":seconds(start),"fingerprint":{"build_id":VERSION,"hash":VERSION,"files":1,"stale":false}})
}
struct App {
    service: Arc<Service>,
    cache: Mutex<Option<(Instant, Vec<Value>)>>,
    cards: PathBuf,
}
impl App {
    fn invalidate(&self) {
        *self.cache.lock().unwrap() = None;
    }
    fn list(&self) -> Vec<Value> {
        let mut cache = self.cache.lock().unwrap();
        if cache
            .as_ref()
            .is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(2))
        {
            *cache = Some((Instant::now(), books(&self.service.root)));
        }
        let mut result = cache.as_ref().unwrap().1.clone();
        for b in &mut result {
            let path = self.service.root.join(b["name"].as_str().unwrap());
            let pdf = ms(path.join("main.pdf"));
            if pdf != number(&b["pdf"]["mtime"]) as u64 {
                b["pdf"] = json!({"exists":pdf>0,"mtime":pdf,"fresh":pdf>0&&pdf+1000>=number(&b["mtime"]) as u64});
            }
        }
        result
    }
    fn route(&self, mut req: Request) -> io::Result<()> {
        let post = *req.method() == Method::Post;
        if !post && !matches!(req.method(), Method::Get | Method::Head) {
            return error(req, 405, "method not allowed");
        }
        let raw = req.url().to_string();
        let (url, query) = raw.split_once('?').unwrap_or((&raw, ""));
        let decode = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
        let route = decode(url);
        let map: HashMap<_, _> = query
            .split('&')
            .filter_map(|q| q.split_once('='))
            .map(|(k, v)| (decode(k), decode(v)))
            .collect();
        let get = |k: &str| map.get(k).map_or("", String::as_str);
        let s = &self.service;
        let mut body = Value::Null;
        if post {
            let mut data = vec![];
            req.as_reader()
                .take(16 * 1024 * 1024 + 1)
                .read_to_end(&mut data)?;
            if data.len() > 16 * 1024 * 1024 {
                return error(req, 413, "request too large");
            }
            body = serde_json::from_slice(&data).unwrap_or_default();
            if !body.is_object() {
                return error(req, 400, "bad request");
            }
            if route == "/api/newbook" {
                let v = create(&s.root, body["name"].as_str().unwrap_or(""));
                self.invalidate();
                return send(req, 200, v);
            }
            if !matches!(
                route.as_str(),
                "/api/compile" | "/api/write" | "/api/preload"
            ) {
                return error(req, 404, "unknown endpoint");
            }
        } else {
            if route == "/" || route == "/index.html" {
                return req.respond(
                    Response::empty(302).with_header(header("Location", "pdf/index.html")),
                );
            }
            if route == "/api/books" {
                return send(req, 200, json!(self.list()));
            }
            if !route.starts_with("/api/") && !route.starts_with("/img/") {
                let key = route.trim_start_matches('/');
                if let Some(bytes) = embedded(key) {
                    let file = self.cards.join(key);
                    if file.is_file() {
                        return send_file(req, &file);
                    }
                    return req.respond(
                        Response::from_data(bytes)
                            .with_header(header("Content-Type", mime(key)))
                            .with_header(header("Cache-Control", "no-store")),
                    );
                }
                return error(req, 404, "not found");
            }
        }
        let image = route.strip_prefix("/img/").and_then(|r| r.rsplit_once('/'));
        let name = if post {
            body["book"].as_str().unwrap_or("")
        } else {
            image.map_or_else(|| get("book"), |v| v.0)
        };
        let found = self.list().into_iter().find(|v| v["name"] == name);
        let dir = s.root.join(name);
        if route == "/api/health" {
            return send(req, 200, health(s, found.as_ref().map(|_| dir.as_path())));
        }
        let Some(b) = found else {
            return error(req, 404, "book not found");
        };
        let tex = b["texName"].as_str().unwrap();
        if let Some((_, f)) = image {
            if !leaf(f) || !b["images"].as_array().unwrap().iter().any(|v| v == f) {
                return error(req, 404, "not found");
            }
            return send_file(req, &dir.join(f));
        }
        let chunk_map = || {
            document::split(&read(dir.join(tex)))
                .map(|d| d.map())
                .unwrap_or_default()
        };
        let value = match (post, route.as_str()) {
            (true, "/api/preload") => {
                let ready = s.snapshot()["books"].get(name).is_none()
                    && s.tools
                        .as_ref()
                        .is_some_and(|tools| crate::warm::on_open(&dir, tools));
                json!({"ok":true,"scheduled":ready})
            }
            (true, "/api/compile") => {
                let wait = if body["wait"] == true {
                    let seconds = match body.get("timeout_s") {
                        None => Some(600.),
                        Some(v) => v.as_f64().or_else(|| v.as_str()?.parse().ok()),
                    };
                    let Some(secs) = seconds.filter(|&x| x.is_finite() && x > 0. && x < 1e12)
                    else {
                        return error(req, 400, "timeout_s 必须为正数");
                    };
                    Some(secs)
                } else {
                    None
                };
                let v = s.request(name, body["async"] == true, wait);
                self.invalidate();
                return send(req, if v["busy"] == true { 409 } else { 200 }, v);
            }
            (true, "/api/write") => {
                let f = body["file"].as_str().unwrap_or("");
                if !leaf(f) || !f.to_ascii_lowercase().ends_with(".tex") {
                    return error(req, 400, "only .tex writable");
                }
                let p = dir.join(f);
                if !p.is_file() || !regular(&p) {
                    return error(req, 403, "refusing to create new file");
                }
                let Some(text) = body["content"].as_str() else {
                    return error(req, 400, "missing content");
                };
                if let Err(e) = atom(&p, text) {
                    return error(req, 500, &e.to_string());
                }
                self.invalidate();
                json!({"ok":true,"file":f})
            }
            (false, "/api/read") => {
                json!({"texName":tex,"text":read(dir.join(tex)),"images":b["images"],"pdf":b["pdf"]})
            }
            (false, "/api/events") => return crate::events::stream(req, name, &dir),
            #[cfg(windows)]
            (false, "/api/render") => {
                let path = dir.join("main.pdf");
                let num = |key| get(key).parse::<u32>().unwrap_or(0);
                if regular(&path)
                    && let Some((data, hit)) = crate::render::page(
                        path,
                        get("v").parse().unwrap_or(0),
                        (num("page"), num("w"), num("h")),
                    )
                {
                    return req.respond(
                        Response::from_data(data.to_vec())
                            .with_header(header("Content-Type", "image/png"))
                            .with_header(header("Cache-Control", "no-store"))
                            .with_header(header(
                                "X-Render-Cache",
                                if hit { "hit" } else { "miss" },
                            )),
                    );
                }
                return error(req, 409, "page unavailable");
            }
            (false, "/api/pdf") => return send_file(req, &dir.join("main.pdf")),
            (false, "/api/history") => {
                let state = s.snapshot();
                let reconcile = get("reconcile") == "1" && state["books"].get(name).is_none();
                let latest = get("limit") == "1";
                let rows = service::records(&dir, reconcile, if latest { 1 } else { 200 });
                json!({"ok":true,"records":rows,"compile":state,"chunk_map":if latest{vec![]}else{chunk_map()},"tex":tex})
            }
            (false, "/api/log") => {
                let p = dir.join(".build/main.log");
                json!({"ok":true,"book":name,"tex":tex,"exists":p.is_file(),"text":tail(&read(&p),2000000),"mtime":p.is_file().then(||ms(&p)),"size":size(&p),"chunks":chunk_map()})
            }
            (false, "/api/sync") => {
                let num = |k: &str, v: f64| {
                    if get(k).is_empty() {
                        Some(v)
                    } else {
                        get(k).parse::<f64>().ok().filter(|x| x.is_finite())
                    }
                };
                let (Some(p), Some(x), Some(y)) = (num("page", 1.), num("x", 0.), num("y", 0.))
                else {
                    return error(req, 400, "坐标参数不对");
                };
                lookup::lookup(&dir, tex, p as i64, x, y)
            }
            _ => return error(req, 404, "not found"),
        };
        send(req, 200, value)
    }
}
fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}
fn send_file(req: Request, path: &Path) -> io::Result<()> {
    if !regular(path) {
        return error(req, 404, "not found");
    }
    let Ok(f) = fs::File::open(path) else {
        return error(req, 404, "not found");
    };
    req.respond(
        Response::from_file(f)
            .with_header(header("Content-Type", mime(&path_str(path))))
            .with_header(header("Cache-Control", "no-store")),
    )
}
fn send(req: Request, status: u16, value: Value) -> io::Result<()> {
    req.respond(
        Response::from_data(serde_json::to_vec(&value).unwrap())
            .with_status_code(status)
            .with_header(header("Content-Type", "application/json; charset=utf-8"))
            .with_header(header("Cache-Control", "no-store")),
    )
}
fn error(req: Request, code: u16, msg: &str) -> io::Result<()> {
    send(req, code, json!({"ok":false,"error":msg}))
}

pub fn start(args: &[String]) -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let initial = ns(&exe);
    let mut root = exe
        .ancestors()
        .skip(1)
        .find(|p| p.join(".claude/preview/pdf/card.json").is_file())
        .unwrap_or_else(|| exe.parent().unwrap())
        .to_owned();
    let mut port = 8765u16;
    let mut no_open = false;
    let mut doctor = false;
    let mut restart = false;
    let mut compile = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--root" => {
                root = std::path::absolute(iter.next().ok_or("缺少书稿根目录")?)
                    .map_err(|e| e.to_string())?
            }
            "--port" => {
                port = iter
                    .next()
                    .ok_or("缺少端口")?
                    .parse()
                    .map_err(|_| "端口无效")?
            }
            "--no-open" => no_open = true,
            "--doctor" => doctor = true,
            "--auto-restart" => restart = true,
            "compile" => compile = Some(iter.next().ok_or("缺少书稿名")?),
            "--version" => {
                println!("PDFComplier {VERSION}");
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "PDFComplier [compile BOOK] [--port 8765] [--root DIR] [--no-open] [--auto-restart] [--doctor]"
                );
                return Ok(());
            }
            _ => return Err(format!("未知选项 {arg}")),
        }
    }
    if !root.is_dir() {
        return Err("书稿根目录不存在".into());
    }
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(tex::capacity())
        .build_global();
    let cards = root.join(".claude/preview");
    let service = Service::new(root, compile.is_none());
    if doctor {
        println!("{}", health(&service, None));
        return Ok(());
    }
    if let Some(book) = compile {
        if !books(&service.root)
            .iter()
            .any(|v| v["name"] == book.as_str())
        {
            return Err("book not found".into());
        }
        let result = service.request(book, false, None);
        println!("{result}");
        return if result["ok"] == true {
            Ok(())
        } else {
            Err("编译失败".into())
        };
    }
    let server = (port..=port.saturating_add(9))
        .find_map(|p| Server::http(("127.0.0.1", p)).ok())
        .ok_or("无法绑定本地端口")?;
    let url = format!("http://{}/", server.server_addr());
    println!(
        "PDFComplier {VERSION} {url}\n书稿根目录 {}",
        service.root.display()
    );
    if !no_open {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("rundll32.exe")
                .args(["url.dll,FileProtocolHandler", &url])
                .spawn();
        }
    }
    let app = Arc::new(App {
        service,
        cache: Mutex::default(),
        cards,
    });
    loop {
        if restart && ns(&exe) != initial && app.service.snapshot()["status"] == "idle" {
            break;
        }
        if let Some(req) = server
            .recv_timeout(Duration::from_secs(3))
            .map_err(|e| e.to_string())?
        {
            let a = app.clone();
            thread::spawn(move || {
                if let Err(e) = a.route(req) {
                    eprintln!("HTTP {e}");
                }
            });
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resources() {
        for path in [
            "pdf/index.html",
            "pdf/js/compile.js",
            "pdf/lib/pdfjs/pdf.worker.min.js",
            "log/js/log.js",
        ] {
            assert!(embedded(path).is_some());
        }
        assert!(embedded("pdf/backend/tex/anything").is_none());
        for name in ["../a.tex", "x:y.tex", ".secret.tex", "x\\a.tex", ".."] {
            assert!(!leaf(name));
        }
    }
}
