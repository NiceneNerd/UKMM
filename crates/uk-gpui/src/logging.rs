//! Logging.
//!
//! GPUI Kit installs no subscriber, so the application owns one. `tracing-log`
//! forwards every `log` record to `tracing`, keeping the domain crates unchanged.
//! Layers write to stderr, append to `<config>/log.txt`, and copy application
//! records into [`LogBuffer`] for the Log panel. The console defaults to
//! warnings and the file to `info`; `RUST_LOG` overrides both.

use std::{fmt::Write as _, fs::OpenOptions, io::Write as _, path::PathBuf, sync::LazyLock};

use flume::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use tracing::{Event, Subscriber, field::Visit};
use tracing_subscriber::{
    EnvFilter, Layer, fmt, layer::SubscriberExt, registry::LookupSpan, util::SubscriberInitExt,
};
use uk_app::model::Settings;

const BUFFER_CAPACITY: usize = 1024;

/// The targets the in-app Log panel shows. Framework chatter belongs in the log
/// file, not in a panel the user reads.
const PANEL_TARGET_PREFIX: &str = "uk";

/// The target `tracing-log` gives every record it forwards; the original target
/// moves to the `log.target` field.
const LOG_TARGET: &str = "log";

#[derive(Debug, Clone)]
pub struct LogLine {
    pub level:   String,
    pub message: String,
    pub time:    String,
    pub target:  String,
}

#[derive(Default)]
pub struct LogBuffer {
    lines: Mutex<Vec<LogLine>>,
    progress: Mutex<Option<String>>,
    subscribers: Mutex<Vec<Sender<()>>>,
}

impl LogBuffer {
    /// Appends a record, evicting the oldest when the buffer is full.
    fn push(&self, line: LogLine) {
        let mut lines = self.lines.lock();
        if lines.len() >= BUFFER_CAPACITY {
            lines.remove(0);
        }
        lines.push(line);
        drop(lines);
        self.wake();
    }

    pub fn lines(&self) -> Vec<LogLine> {
        self.lines.lock().clone()
    }

    pub fn progress(&self) -> Option<String> {
        self.progress.lock().clone()
    }

    pub fn set_progress(&self, progress: Option<String>) {
        *self.progress.lock() = progress;
        self.wake();
    }

    fn wake(&self) {
        // The channels are unbounded, so this never blocks the thread that
        // logged, and each subscriber sees every update.
        for subscriber in self.subscribers.lock().iter() {
            let _ = subscriber.send(());
        }
    }

    /// Clears records and wakes panel observers.
    pub fn clear(&self) {
        self.lines.lock().clear();
        self.wake();
    }

    pub fn subscribe(&self) -> Receiver<()> {
        let (sender, receiver) = unbounded();
        self.subscribers.lock().push(sender);
        receiver
    }
}

pub static LOG_BUFFER: LazyLock<LogBuffer> = LazyLock::new(LogBuffer::default);

static LOG_PATH: LazyLock<PathBuf> = LazyLock::new(|| Settings::config_dir().join("log.txt"));

pub fn init() {
    init_at_with_debug(LOG_PATH.clone(), debug_requested());
}

pub fn init_at(path: PathBuf) {
    init_at_with_debug(path, false);
}

/// `debug` lowers the default console and file filters; `RUST_LOG` wins.
fn init_at_with_debug(path: PathBuf, debug: bool) {
    let console_default = if debug { "debug" } else { "warn" };
    let file_default = if debug { "debug" } else { "info" };
    let console =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(console_default));
    let file = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(file_default));
    // The Log panel exposes Debug and Trace filters, so the buffer must receive
    // every level. `BufferLayer` drops framework targets instead.
    let panel = EnvFilter::new("trace");

    let sink = LogFile::open(path);

    let result = tracing_subscriber::registry()
        .with(
            fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(console),
        )
        .with(FileLayer { file: sink }.with_filter(file))
        .with(BufferLayer.with_filter(panel))
        .try_init();
    if let Err(error) = result {
        eprintln!("failed to install the log subscriber: {error}");
    }
}

fn debug_requested() -> bool {
    std::env::args_os().any(|argument| argument == "--debug")
}

/// Copies application records into [`LOG_BUFFER`].
struct BufferLayer;

impl<S> Layer<S> for BufferLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);

        // The `log` bridge normalizes every forwarded record to the target
        // `log` and keeps the original target in the `log.target` field.
        let target = match event.metadata().target() {
            LOG_TARGET => visitor.log_target.as_deref().unwrap_or(LOG_TARGET),
            target => target,
        };
        if !target.starts_with(PANEL_TARGET_PREFIX) {
            return;
        }

        // Keep the legacy logger's progress protocol for operations that do
        // not publish a `Snapshot::progress` value.
        if visitor.message == "CLEARPROGRESS" {
            LOG_BUFFER.set_progress(None);
            return;
        }
        if let Some(progress) = visitor.message.strip_prefix("PROGRESS") {
            LOG_BUFFER.set_progress(Some(progress.to_string()));
            return;
        }

        LOG_BUFFER.push(LogLine {
            level:   event.metadata().level().to_string(),
            message: visitor.message,
            time:    now(),
            target:  target.to_string(),
        });
    }
}

struct FileLayer {
    file: Option<LogFile>,
}

impl<S> Layer<S> for FileLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        let Some(file) = &self.file else {
            return;
        };
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);
        file.write(&format!(
            "[{}] {} {}\n",
            now(),
            event.metadata().level(),
            visitor.message
        ));
    }
}

struct LogFile {
    handle: Mutex<Option<std::fs::File>>,
}

impl LogFile {
    /// Replaces the previous run's log file.
    fn open(path: PathBuf) -> Option<Self> {
        if let Some(parent) = path.parent() {
            let _ = fs_err::create_dir_all(parent);
        }
        let _ = fs_err::remove_file(&path);
        let handle = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        Some(Self {
            handle: Mutex::new(handle),
        })
    }

    fn write(&self, line: &str) {
        let mut handle = self.handle.lock();
        if let Some(handle) = handle.as_mut() {
            let _ = handle.write_all(line.as_bytes());
        }
    }
}

#[derive(Default)]
struct MessageVisitor {
    message:    String,
    /// The original target of a record the `log` bridge forwarded.
    log_target: Option<String>,
}

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => {
                // The `log` bridge records the formatted arguments as a
                // `Debug` value, so the message arrives quoted.
                let mut text = format!("{value:?}");
                if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 {
                    text.remove(0);
                    text.pop();
                }
                self.message.push_str(&text);
            }
            "log.target" => self.log_target = Some(format!("{value:?}")),
            _ => {}
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "message" => self.message.push_str(value),
            "log.target" => self.log_target = Some(value.to_string()),
            _ => {}
        }
    }
}

fn now() -> String {
    let mut out = String::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // A civil date from the Unix epoch, without pulling in a date library.
    let days = (now / 86_400) as i64;
    let seconds = now % 86_400;
    let (year, month, day) = civil_from_days(days);
    let _ = write!(
        out,
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    );
    out
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
