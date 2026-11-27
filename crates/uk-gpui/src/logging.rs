//! Logging.
//!
//! GPUI Kit installs no logging subscriber of its own, so the application
//! owns one. The domain crates log through `log`, GPUI through `tracing`, and
//! this module joins the two:
//!
//! - `tracing-subscriber`'s `tracing-log` feature forwards every `log` record to `tracing`, so the
//!   domain crates keep using `log` unchanged.
//! - A subscriber with an `EnvFilter` writes to stderr.
//! - [`LogBuffer`] keeps the most recent records for the Log panel, including debug and trace
//!   records from application targets.
//! - A file layer appends to `<config>/log.txt`, like the EGUI frontend did.
//!
//! The console is quiet by default (warnings and errors); the log file keeps
//! everything at `info` and above. `RUST_LOG` overrides both. The in-memory
//! panel always captures every level for its application targets.

use std::{fmt::Write as _, fs::OpenOptions, io::Write as _, path::PathBuf, sync::LazyLock};

use flume::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use tracing::{Event, Subscriber, field::Visit};
use tracing_subscriber::{
    EnvFilter, Layer, fmt, layer::SubscriberExt, registry::LookupSpan, util::SubscriberInitExt,
};
use uk_app::model::Settings;

/// How many records the in-memory buffer keeps.
const BUFFER_CAPACITY: usize = 1024;

/// The targets the in-app log panel shows.
///
/// The EGUI frontend showed only the application's own records; the framework's
/// chatter belongs in the log file, not in a panel the user reads.
const PANEL_TARGET_PREFIX: &str = "uk";

/// The target the `log` bridge gives to every record it forwards.
///
/// The original target travels in the `log.target` field instead.
const LOG_TARGET: &str = "log";

/// One record in the log buffer.
#[derive(Debug, Clone)]
pub struct LogLine {
    /// The level, as a short name (`INFO`, `WARN`, …).
    pub level:   String,
    /// The formatted message.
    pub message: String,
    /// The time the record was logged.
    pub time:    String,
    /// The original target that produced the record.
    pub target:  String,
}

/// The in-memory log buffer the Log panel renders.
#[derive(Default)]
pub struct LogBuffer {
    lines: Mutex<Vec<LogLine>>,
    /// The latest legacy `PROGRESS` message.
    progress: Mutex<Option<String>>,
    /// Wakes every frontend observer when the buffer changes.
    subscribers: Mutex<Vec<Sender<()>>>,
}

impl LogBuffer {
    /// Appends a record, dropping the oldest one when the buffer is full.
    fn push(&self, line: LogLine) {
        let mut lines = self.lines.lock();
        if lines.len() >= BUFFER_CAPACITY {
            lines.remove(0);
        }
        lines.push(line);
        drop(lines);
        self.wake();
    }

    /// The buffered records, oldest first.
    pub fn lines(&self) -> Vec<LogLine> {
        self.lines.lock().clone()
    }

    /// The latest legacy `PROGRESS` message, if one is active.
    pub fn progress(&self) -> Option<String> {
        self.progress.lock().clone()
    }

    /// Sets the latest legacy `PROGRESS` message and wakes every observer.
    pub fn set_progress(&self, progress: Option<String>) {
        *self.progress.lock() = progress;
        self.wake();
    }

    /// Wakes every observer of this buffer.
    fn wake(&self) {
        // The channels are unbounded, so this never blocks the thread that
        // logged. Every subscriber has its own channel and therefore sees
        // every update.
        for subscriber in self.subscribers.lock().iter() {
            let _ = subscriber.send(());
        }
    }

    /// Removes every buffered record.
    ///
    /// Clearing also wakes subscribers so the Log panel can remove the old
    /// records immediately.
    pub fn clear(&self) {
        self.lines.lock().clear();
        self.wake();
    }

    /// A receiver that gets a message whenever the buffer changes.
    pub fn subscribe(&self) -> Receiver<()> {
        let (sender, receiver) = unbounded();
        self.subscribers.lock().push(sender);
        receiver
    }
}

/// The process-wide log buffer.
pub static LOG_BUFFER: LazyLock<LogBuffer> = LazyLock::new(LogBuffer::default);

/// The file the records are written to.
static LOG_PATH: LazyLock<PathBuf> = LazyLock::new(|| Settings::config_dir().join("log.txt"));

/// Installs the subscriber, the `log` bridge, and the file sink.
pub fn init() {
    init_at_with_debug(LOG_PATH.clone(), debug_requested());
}

/// Installs the subscriber, the `log` bridge, and a file sink at `path`.
///
/// The path is a parameter so a test can keep its log out of the user's
/// config directory.
pub fn init_at(path: PathBuf) {
    init_at_with_debug(path, false);
}

/// Installs the subscriber, the `log` bridge, and a file sink at `path`.
///
/// `debug` lowers the default console and file filters when the application
/// was launched with `--debug`. `RUST_LOG` still takes precedence.
fn init_at_with_debug(path: PathBuf, debug: bool) {
    let console_default = if debug { "debug" } else { "warn" };
    let file_default = if debug { "debug" } else { "info" };
    let console =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(console_default));
    let file = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(file_default));
    // The Log panel exposes Debug and Trace filters, so the in-memory buffer
    // must receive every level. The target-prefix check in `BufferLayer`
    // keeps framework chatter out of the panel.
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

/// Whether the application was launched with verbose logging enabled.
fn debug_requested() -> bool {
    std::env::args_os().any(|argument| argument == "--debug")
}

/// A layer that copies the application's own records into the in-memory buffer.
struct BufferLayer;

impl<S> Layer<S> for BufferLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &Event<'_>, _ctx: tracing_subscriber::layer::Context<'_, S>) {
        let mut visitor = MessageVisitor::default();
        event.record(&mut visitor);

        // The `log` bridge normalizes every `log` record to the target `log`
        // and keeps the original target in the `log.target` field.
        let target = match event.metadata().target() {
            LOG_TARGET => visitor.log_target.as_deref().unwrap_or(LOG_TARGET),
            target => target,
        };
        if !target.starts_with(PANEL_TARGET_PREFIX) {
            return;
        }

        // Preserve the legacy logger's progress protocol for operations that
        // do not publish a `Snapshot::progress` value.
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

/// A layer that appends every record to the log file.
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

/// The log file, opened for appending.
struct LogFile {
    handle: Mutex<Option<std::fs::File>>,
}

impl LogFile {
    /// Opens the log file, replacing an old one.
    ///
    /// The EGUI frontend kept one run's log per file; the same is true here.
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

/// Collects the message of a tracing event.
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

/// The current time, as `YYYY-MM-DD HH:MM:SS`.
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

/// Converts a day count since the Unix epoch into a civil date.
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
