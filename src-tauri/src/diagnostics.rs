use chrono::Utc;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        mpsc::{self, SyncSender},
    },
    thread,
};

const MAX_LOG_BYTES: u64 = 1_024 * 1_024; // 1 MB rotation cap

static LOG_TX: OnceLock<SyncSender<String>> = OnceLock::new();

pub fn init(data_dir: &Path) {
    let path = data_dir.join("gloss.log");
    let (tx, rx) = mpsc::sync_channel::<String>(256);
    if LOG_TX.set(tx).is_ok() {
        let _ = thread::Builder::new()
            .name("gloss-diagnostics".to_owned())
            .spawn(move || writer_loop(path, rx));
    }
    install_panic_hook();
    record(format!("app started version={}", env!("CARGO_PKG_VERSION")));
}

/// Non-blocking diagnostic logger: never performs disk I/O on UI or hotkey threads.
pub fn record(message: impl AsRef<str>) {
    let Some(tx) = LOG_TX.get() else {
        return;
    };
    let clean = message.as_ref().replace(['\r', '\n'], " ");
    let line = format!("{} {clean}\n", Utc::now().to_rfc3339());
    let _ = tx.try_send(line);
}

fn writer_loop(path: PathBuf, rx: mpsc::Receiver<String>) {
    while let Ok(line) = rx.recv() {
        rotate_if_oversized(&path);
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = file.write_all(line.as_bytes());
            // Drain any additional queued lines in one open/write batch.
            while let Ok(extra) = rx.try_recv() {
                let _ = file.write_all(extra.as_bytes());
            }
        }
    }
}

fn rotate_if_oversized(path: &Path) {
    if let Ok(meta) = fs::metadata(path)
        && meta.len() >= MAX_LOG_BYTES
    {
        let backup = path.with_extension("log.old");
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(path, &backup);
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        record(format!("panic: {info}"));
        previous(info);
    }));
}
