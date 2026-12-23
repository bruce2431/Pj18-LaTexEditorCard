//! Per-book server-sent events. Reconnects replay the latest durable result.
use crate::{service, util::ms};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    path::Path,
    sync::{Mutex, mpsc},
    time::Duration,
};
use tiny_http::Request;
struct Listener {
    book: String,
    tx: mpsc::SyncSender<Value>,
    id: u64,
}
static LIST: Mutex<Vec<Listener>> = Mutex::new(Vec::new());
pub fn finish(book: &str, rec: &Value) {
    let event = summary(rec);
    LIST.lock()
        .unwrap()
        .retain(|l| l.book != book || l.tx.try_send(event.clone()).is_ok());
}
// The log card reads the full ledger. Don't copy per-chunk diagnostics into each queue.
fn summary(rec: &Value) -> Value {
    let mut event = json!({});
    for key in [
        "ts",
        "started_at",
        "ok",
        "mtime",
        "mode",
        "elapsed",
        "reason",
        "reason_code",
        "error",
    ] {
        if let Some(v) = rec.get(key) {
            event[key] = v.clone();
        }
    }
    event
}
pub fn stream(req: Request, book: &str, dir: &Path) -> io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::sync_channel(4);
    {
        let mut list = LIST.lock().unwrap();
        if list.len() >= 48 {
            return req.respond(tiny_http::Response::empty(503));
        }
        list.push(Listener {
            book: book.into(),
            tx,
            id,
        });
    }
    let mut out = req.into_writer();
    let mut send = || -> io::Result<()> {
        write!(
            out,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\nretry: 1200\n\n"
        )?;
        let pdf = dir.join("main.pdf");
        let mut rec = service::records(dir, false, 1)
            .into_iter()
            .next()
            .map(|record| summary(&record))
            .unwrap_or_default();
        loop {
            let stamp = ms(&pdf);
            // EventSource hides comment-only pings. A data heartbeat lets the viewer
            // detect a proxy that keeps the socket open but buffers all later frames.
            writeln!(out, "data: {}\n", json!({"record":rec,"mtime":stamp}))?;
            out.flush()?;
            // A manual replacement by a different program bypasses the compile service.
            rec = match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) => Value::Null,
                Err(_) => break,
            };
        }
        Ok(())
    };
    let _ = send();
    LIST.lock().unwrap().retain(|l| l.id != id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_subscribers_receive_compact_results() {
        let (tx, rx) = mpsc::sync_channel(1);
        LIST.lock().unwrap().push(Listener {
            book: "events-test".into(),
            tx,
            id: u64::MAX,
        });
        let rec =
            json!({"ts":2,"started_at":1,"ok":false,"error":"test","log":"large","timings":[1]});
        finish("another-book", &rec);
        assert!(rx.try_recv().is_err());
        finish("events-test", &rec);
        assert_eq!(
            rx.try_recv().unwrap(),
            json!({"ts":2,"started_at":1,"ok":false,"error":"test"})
        );
        drop(rx);
        finish("events-test", &rec);
        assert!(LIST.lock().unwrap().iter().all(|l| l.id != u64::MAX));
    }
}
