//! One MTA owns the native document. Its memory stream never locks main.pdf.
use crate::util::ns;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, OnceLock, mpsc},
    time::Duration,
};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
    core::Result,
};

type Pixels = Arc<[u8]>;
type Key = (u32, u32, u32);
const MAX_PIXELS: u32 = 16_000_000;
// Windows.Data.Pdf may supersample both axes (1.8x on the test machine).
// Leave room in the native bitmap budget before allocating the WinRT surface.
fn dimensions(w: u32, h: u32) -> (u32, u32) {
    let ratio = (4_000_000. / (w as f64 * h as f64)).sqrt().min(1.);
    (
        ((w as f64 * ratio) as u32).max(1),
        ((h as f64 * ratio) as u32).max(1),
    )
}
struct Job {
    path: PathBuf,
    stamp: u64,
    key: Key,
    reply: mpsc::Sender<Option<(Pixels, bool)>>,
}
static WORKER: OnceLock<mpsc::SyncSender<Job>> = OnceLock::new();

pub fn page(path: PathBuf, v: u64, key: Key) -> Option<(Pixels, bool)> {
    let (n, w, h) = key;
    let stamp = ns(&path);
    if v == 0
        || stamp / 1_000_000 != v
        || n == 0
        || w == 0
        || h == 0
        || w > 8192
        || h > 8192
        || w * h > MAX_PIXELS
        || crate::util::size(&path) > 128 * 1024 * 1024
    {
        return None;
    }
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Job>(12);
        std::thread::spawn(move || {
            // This thread runs until process exit.
            if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                return;
            }
            let mut active = None;
            for job in rx {
                let answer = draw(&job, &mut active).unwrap_or_else(|e| {
                    eprintln!("PDF render {e}");
                    None
                });
                let _ = job
                    .reply
                    .send(answer.filter(|_| ns(&job.path) == job.stamp));
            }
        });
        tx
    });
    let (reply, rx) = mpsc::channel();
    let (w, h) = dimensions(w, h);
    tx.try_send(Job {
        path,
        stamp,
        key: (n, w, h),
        reply,
    })
    .ok()?;
    rx.recv_timeout(Duration::from_secs(6)).ok()?
}

struct Cache {
    path: PathBuf,
    stamp: u64,
    doc: PdfDocument,
    entries: VecDeque<(Key, Pixels)>,
    bytes: usize,
}
fn draw(job: &Job, active: &mut Option<Cache>) -> Result<Option<(Pixels, bool)>> {
    if ns(&job.path) != job.stamp {
        return Ok(None);
    }
    if active
        .as_ref()
        .is_none_or(|d| d.path != job.path || d.stamp != job.stamp)
    {
        let Ok(data) = std::fs::read(&job.path) else {
            return Ok(None);
        };
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(&data)?;
        writer.StoreAsync()?.get()?;
        writer.DetachStream()?;
        stream.Seek(0)?;
        let doc = PdfDocument::LoadFromStreamAsync(&stream)?.get()?;
        *active = Some(Cache {
            path: job.path.clone(),
            stamp: job.stamp,
            doc,
            entries: VecDeque::new(),
            bytes: 0,
        });
    }
    let d = active.as_mut().unwrap();
    if let Some(i) = d.entries.iter().position(|x| x.0 == job.key) {
        let item = d.entries.remove(i).unwrap();
        let img = item.1.clone();
        d.entries.push_back(item);
        return Ok(Some((img, true)));
    }
    let (n, w, h) = job.key;
    if n > d.doc.PageCount()? {
        return Ok(None);
    }
    let page = d.doc.GetPage(n - 1)?;
    let opts = PdfPageRenderOptions::new()?;
    opts.SetDestinationWidth(w)?;
    opts.SetDestinationHeight(h)?;
    let out = InMemoryRandomAccessStream::new()?;
    let op = page.RenderWithOptionsToStreamAsync(&out, &opts)?.get();
    page.Close()?;
    op?;
    let len = out.Size()?;
    if len > 48 * 1024 * 1024 {
        return Ok(None);
    }
    out.Seek(0)?;
    let reader = DataReader::CreateDataReader(&out)?;
    if reader.LoadAsync(len as u32)?.get()? as u64 != len {
        return Ok(None);
    }
    let mut buf = vec![0; len as usize];
    reader.ReadBytes(&mut buf)?;
    if buf.len() < 24 || !buf.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(None);
    }
    let width = u32::from_be_bytes(buf[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(buf[20..24].try_into().unwrap());
    if width.saturating_mul(height) > MAX_PIXELS {
        return Ok(None);
    }
    let img: Pixels = buf.into();
    d.bytes += img.len();
    d.entries.push_back((job.key, img.clone()));
    while d.bytes > 64 * 1024 * 1024 || d.entries.len() > 40 {
        d.bytes -= d.entries.pop_front().unwrap().1.len();
    }
    Ok(Some((img, false)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limit_supersampled_page_size() {
        assert_eq!(dimensions(561, 793), (561, 793));
        for (w, h) in [(2400, 3394), (4000, 4000), (8192, 1)] {
            let (x, y) = dimensions(w, h);
            assert!(x > 0 && y > 0 && x * y <= MAX_PIXELS / 4);
            assert!((x * h).abs_diff(y * w) <= w.max(h));
        }
    }
}
