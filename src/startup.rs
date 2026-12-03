//! The shared startup path.
//!
//! Both frontends (`ukmm` and `ukmm-legacy`) do the same work before the UI
//! starts: attach the console on Windows, install the rustls provider, run
//! the CLI when the arguments ask for it, start the one-click IPC listener,
//! and turn a frontend failure or panic into a visible error and a failed
//! process exit.

use std::{any::Any, ffi::OsString, path::Path};

use anyhow_ext::{Context, Result};
use flume::Receiver;
use uk_app::{host::oneclick::IpcMessage, model::Platform};
use uk_cli::Ukmm;

#[cfg(target_os = "windows")]
#[link(name = "Kernel32")]
unsafe extern "system" {
    fn AttachConsole(pid: i32) -> bool;
}

#[cfg(target_os = "windows")]
#[link(name = "User32")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: i32, message: *const u16, title: *const u16, utype: usize) -> i32;
}

/// Runs the application: the CLI when the arguments ask for it, the frontend
/// otherwise.
pub fn run(gui: impl FnOnce(Receiver<IpcMessage>, Option<Platform>) -> Result<()>) -> Result<()> {
    // Consume the private restart marker before any startup work can create a
    // thread. The marker belongs only to this process and must not leak into
    // children started by the frontend.
    let replacement = consume_replacement_marker();

    #[cfg(target_os = "windows")]
    unsafe {
        AttachConsole(-1);
    }

    // I don't know why I need this and I hate it. Installing the provider can
    // legitimately fail when another provider was installed first; in that
    // case rustls will use the provider that is already active.
    if rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .is_err()
    {
        log::debug!("A rustls crypto provider was already installed");
    }

    let args: Vec<OsString> = std::env::args_os().collect();
    let (mode, request) = match parse_mode_override(&args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("Error: {error}");
            eprintln!("Run `ukmm --help` for usage.");
            std::process::exit(2);
        }
    };

    let cli_error = match Ukmm::from_env() {
        Ok(command) => {
            // The CLI owns its debug logger. The GUI frontends install their
            // own logging stack later; installing env_logger here would claim
            // the global `log` logger and prevent GPUI's tracing/log bridge
            // from forwarding domain records to its panel.
            uk_cli::run(command)?;
            return Ok(());
        }
        Err(e) => {
            if e.is_help() {
                Ukmm::from_env_or_exit();
            }
            e
        }
    };
    let e = cli_error;

    // A malformed CLI invocation must not fall through to the GUI — on a
    // headless machine that would exit 0 while doing nothing. That is any
    // argument naming a subcommand that failed to parse, or a first argument
    // that is neither a flag, a `bcml:` URL, nor an existing path (i.e. a
    // typo'd command).
    let cli_error = is_malformed_cli_invocation(&args);
    if cli_error {
        eprintln!("Error: {e}");
        eprintln!("Run `ukmm --help` for usage.");
        std::process::exit(2);
    }

    install_panic_hook();

    let result = run_gui_stage(replacement, &args, mode, request, gui);
    finish_gui(result, display_error)
}

/// Reports whether a failed CLI parse represents a malformed command rather
/// than a GUI launch.
fn is_malformed_cli_invocation(args: &[OsString]) -> bool {
    args.iter()
        .skip(1)
        .any(|a| uk_cli::SUBCOMMANDS.contains(&a.to_string_lossy().as_ref()))
        || match args.get(1) {
            Some(a) => {
                let s = a.to_string_lossy();
                !s.starts_with('-')
                    && !s.starts_with("bcml:")
                    && !std::path::Path::new(s.as_ref()).exists()
            }
            None => false,
        }
}

/// Reads and removes the private restart marker from this process.
///
/// Environment changes made by a child never affect its parent. Removing the
/// marker here prevents it from being inherited by a later restart.
fn consume_replacement_marker() -> bool {
    let value = std::env::var_os(crate::ipc::REPLACEMENT_ENV);
    consume_replacement_marker_with(value, || {
        // SAFETY: this function is called synchronously at process startup,
        // before the IPC or frontend threads are created. It removes only the
        // private marker and does not mutate the parent environment.
        unsafe { std::env::remove_var(crate::ipc::REPLACEMENT_ENV) };
    })
}

/// Consumes a marker value and reports whether it marks a replacement.
///
/// The removal callback keeps the process-global environment mutation out of
/// deterministic unit tests.
fn consume_replacement_marker_with(value: Option<OsString>, remove: impl FnOnce()) -> bool {
    let replacement = value.as_ref().is_some_and(|value| value == "1");
    if value.is_some() {
        remove();
    }
    replacement
}

/// Parses the `--mode` launch override.
///
/// Returns the requested platform and, when one was requested, the argument
/// that should still be treated as the command-line request. The request
/// argument is the first one that is neither a flag nor the value of
/// `--mode`, so `ukmm --mode switch mod.zip` still opens the mod.
///
/// Without a mode override the request is `None`, and the caller keeps using
/// the first argument as before.
fn parse_mode_override(args: &[OsString]) -> Result<(Option<Platform>, Option<String>)> {
    let mut mode: Option<Platform> = None;
    let mut first_plain: Option<String> = None;
    let mut index = 1;
    while index < args.len() {
        let argument = args[index].to_string_lossy().into_owned();
        if argument == "--mode" {
            let Some(value) = args.get(index + 1) else {
                anyhow_ext::bail!("--mode needs a platform: wiiu or switch");
            };
            mode = Some(parse_mode_value(&value.to_string_lossy())?);
            index += 2;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--mode=") {
            mode = Some(parse_mode_value(value)?);
            index += 1;
            continue;
        }
        if !argument.starts_with('-') && first_plain.is_none() {
            first_plain = Some(argument);
        }
        index += 1;
    }
    // Without a mode override the request keeps its existing meaning: the
    // first argument. Only a launch that overrides the mode has to look past
    // the flag and its value to find the argument it should act on.
    let request = if mode.is_some() { first_plain } else { None };
    Ok((mode, request))
}

/// Parses a platform name for the `--mode` override.
fn parse_mode_value(value: &str) -> Result<Platform> {
    value
        .parse()
        .map_err(|_| anyhow_ext::anyhow!("Unknown platform '{value}' (expected wiiu or switch)"))
}

/// Performs the GUI startup stages and runs the frontend.
fn run_gui_stage(
    replacement: bool,
    args: &[OsString],
    mode: Option<Platform>,
    request: Option<String>,
    gui: impl FnOnce(Receiver<IpcMessage>, Option<Platform>) -> Result<()>,
) -> Result<()> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let base =
            std::env::current_dir().context("Failed to read the current working directory")?;
        let first_arg =
            request.or_else(|| args.get(1).map(|arg| arg.to_string_lossy().into_owned()));
        let initial = initial_message(first_arg.as_deref(), &base)?;
        // A mode override must never be silently dropped by the single-instance
        // guard: the request is not forwarded to a running instance, because
        // that instance cannot honor the requested platform.
        let prepared = if replacement {
            crate::ipc::prepare_replacement(crate::ipc::ADDRESS, initial)?
        } else if mode.is_some() {
            crate::ipc::prepare_local_only(crate::ipc::ADDRESS, initial)?
        } else {
            crate::ipc::prepare(crate::ipc::ADDRESS, initial)?
        };
        let (ipc, warning) = match prepared {
            crate::ipc::Prepared::Local { messages, warning } => (messages, warning),
            crate::ipc::Prepared::Existing if mode.is_some() => {
                return Err(anyhow_ext::anyhow!(
                    "UKMM is already running. Close it before launching with --mode."
                ));
            }
            crate::ipc::Prepared::Forwarded | crate::ipc::Prepared::Existing => {
                return Ok(());
            }
            crate::ipc::Prepared::Unavailable(message) => {
                return Err(anyhow_ext::anyhow!(message));
            }
        };
        if let Some(warning) = warning {
            report_warning(&warning);
        }
        run_frontend(ipc, mode, gui)
    }));

    match result {
        Ok(result) => result,
        Err(payload) => {
            Err(anyhow_ext::anyhow!(
                "Startup panicked: {}",
                panic_message(payload.as_ref())
            ))
        }
    }
}

/// Reports a failed GUI startup and returns the original error.
fn finish_gui(result: Result<()>, display: impl FnOnce(&str)) -> Result<()> {
    if let Err(error) = &result {
        log::error!("The application failed to start: {error:#}");
        flush_logs();
        display(&format!("{error:#}"));
    }
    result
}

/// Installs a panic hook that always captures a backtrace, including in a
/// release GUI process where stderr may not be visible.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!("Frontend panic: {info}\n{backtrace}");
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "Frontend panic: {info}\n{backtrace}");
    }));
}

/// Converts a bare command-line argument into the message to deliver locally
/// or forward to an existing frontend.
fn initial_message(arg: Option<&str>, base: &Path) -> Result<Option<IpcMessage>> {
    let Some(arg) = arg else {
        return Ok(None);
    };
    match uk_app::host::args::classify_arg(Some(arg.to_owned())) {
        uk_app::host::args::ArgAction::OneClick(url) => Ok(Some(IpcMessage::OneClick(url))),
        uk_app::host::args::ArgAction::ModPath(path) => {
            let candidate = if path.is_absolute() {
                path
            } else {
                base.join(path)
            };
            if !candidate.exists() {
                return Ok(None);
            }

            // The receiving frontend may have a different working directory.
            // Canonicalize before forwarding so it always identifies the same
            // file, and propagate a race or permission failure instead of
            // forwarding a path that the receiver cannot resolve.
            let path = fs_err::canonicalize(&candidate).with_context(|| {
                format!(
                    "Failed to canonicalize the mod path {}",
                    candidate.display()
                )
            })?;
            if !path.is_absolute() {
                return Err(anyhow_ext::anyhow!(
                    "The canonical mod path {} is not absolute",
                    path.display()
                ));
            }
            Ok(Some(IpcMessage::OpenMod(path)))
        }
        uk_app::host::args::ArgAction::None => Ok(None),
    }
}

/// Runs the frontend and preserves both initialization errors and panics.
fn run_frontend(
    ipc: Receiver<IpcMessage>,
    mode: Option<Platform>,
    gui: impl FnOnce(Receiver<IpcMessage>, Option<Platform>) -> Result<()>,
) -> Result<()> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gui(ipc, mode))) {
        Ok(result) => result,
        Err(payload) => {
            Err(anyhow_ext::anyhow!(
                "The frontend panicked: {}",
                panic_message(payload.as_ref())
            ))
        }
    }
}

/// Extracts useful text from a panic payload without consuming it.
fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_owned()
    } else {
        "an unknown panic occurred".to_owned()
    }
}

/// Flushes the active logger so panic details are not lost in a GUI process.
fn flush_logs() {
    // A third-party logger must not be able to turn an already handled
    // frontend failure into a second panic.
    let _ = std::panic::catch_unwind(|| log::logger().flush());
}

/// Makes a non-fatal startup recovery diagnostic visible.
fn report_warning(warning: &str) {
    log::warn!("{warning}");
    flush_logs();
    display_warning(warning);
}

/// Shows a non-fatal startup warning to the user.
fn display_warning(warning: &str) {
    #[cfg(target_os = "windows")]
    unsafe {
        let message = wide_string(warning);
        let title = wide_string("UKMM Warning");
        MessageBoxW(0, message.as_ptr(), title.as_ptr(), 0x0 | 0x40);
    }
    #[cfg(not(target_os = "windows"))]
    eprintln!("Warning: {warning}");
}

/// Shows an unrecoverable error to the user.
fn display_error(error: &str) {
    let log_path = uk_app::model::Settings::config_dir().join("log.txt");
    let error_msg = format!(
        "An unrecoverable error occurred. Error details: {error}\n\nMore information may be \
         available in the log file at {}.",
        log_path.display()
    );
    #[cfg(target_os = "windows")]
    unsafe {
        let message = wide_string(&error_msg);
        let title = wide_string("Error");
        MessageBoxW(0, message.as_ptr(), title.as_ptr(), 0x0 | 0x10);
    }
    #[cfg(not(target_os = "windows"))]
    eprintln!("{error_msg}");
}

/// Converts a string to a NUL-terminated UTF-16 buffer for Win32 APIs.
#[cfg(target_os = "windows")]
fn wide_string(value: &str) -> Vec<u16> {
    let mut buffer = value.encode_utf16().collect::<Vec<_>>();
    buffer.push(0);
    buffer
}

#[cfg(test)]
mod tests {
    use flume::unbounded;

    use super::*;

    #[test]
    fn a_mode_override_selects_the_platform() {
        let args = vec![
            OsString::from("ukmm"),
            OsString::from("--mode"),
            OsString::from("switch"),
        ];
        let (mode, request) = parse_mode_override(&args).expect("parse the mode override");
        assert_eq!(mode, Some(Platform::Switch));
        assert_eq!(request, None);
    }

    #[test]
    fn a_mode_override_accepts_the_joined_form_and_keeps_the_request() {
        let args = vec![
            OsString::from("ukmm"),
            OsString::from("--mode=wiiu"),
            OsString::from("mod.zip"),
        ];
        let (mode, request) = parse_mode_override(&args).expect("parse the mode override");
        assert_eq!(mode, Some(Platform::WiiU));
        assert_eq!(request.as_deref(), Some("mod.zip"));
    }

    #[test]
    fn an_unknown_mode_override_is_rejected() {
        let args = vec![
            OsString::from("ukmm"),
            OsString::from("--mode"),
            OsString::from("gamecube"),
        ];
        let error = parse_mode_override(&args).expect_err("reject the unknown platform");
        assert!(error.to_string().contains("gamecube"), "{error}");
    }

    #[test]
    fn a_mode_override_without_a_value_is_rejected() {
        let args = vec![OsString::from("ukmm"), OsString::from("--mode")];
        let error = parse_mode_override(&args).expect_err("reject the missing platform");
        assert!(error.to_string().contains("wiiu or switch"), "{error}");
    }

    #[test]
    fn a_launch_without_a_mode_override_keeps_the_existing_argument_handling() {
        let args = vec![OsString::from("ukmm"), OsString::from("mod.zip")];
        let (mode, request) = parse_mode_override(&args).expect("parse the arguments");
        assert_eq!(mode, None);
        assert_eq!(request, None);
    }

    #[test]
    fn a_mode_only_launch_falls_through_to_the_gui() {
        let args = vec![
            OsString::from("ukmm"),
            OsString::from("--mode"),
            OsString::from("switch"),
        ];
        assert!(Ukmm::from_vec(vec![OsString::from("--mode"), OsString::from("switch")]).is_err());
        assert!(!is_malformed_cli_invocation(&args));
    }

    #[test]
    fn a_mode_override_is_available_to_a_cli_subcommand() {
        let args = vec![
            OsString::from("--mode"),
            OsString::from("nx"),
            OsString::from("list"),
        ];
        let command = Ukmm::from_vec(args).expect("parse the CLI invocation");
        assert_eq!(command.mode.as_deref(), Some("nx"));
        assert!(matches!(command.subcommand, uk_cli::UkmmCmd::List(_)));
    }

    #[test]
    fn a_relative_mod_path_is_canonicalized_before_forwarding() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let path = directory.path().join("mod.zip");
        fs_err::write(&path, b"mod").expect("write the mod fixture");

        let message = initial_message(Some("mod.zip"), directory.path())
            .expect("classify the mod path")
            .expect("create an IPC message");
        let IpcMessage::OpenMod(canonical) = message else {
            panic!("the message must open a mod");
        };
        assert!(canonical.is_absolute());
        assert_eq!(
            canonical,
            fs_err::canonicalize(&path).expect("canonicalize the fixture")
        );
    }

    #[test]
    fn a_frontend_initialization_error_is_propagated() {
        let (_sender, receiver) = unbounded();
        let error = run_frontend(receiver, None, |_, _| {
            Err(anyhow_ext::anyhow!("frontend initialization failed"))
        })
        .expect_err("the frontend error must be returned");
        assert!(error.to_string().contains("frontend initialization failed"));
    }

    #[test]
    fn a_frontend_panic_is_propagated() {
        let (_sender, receiver) = unbounded();
        let error = run_frontend(receiver, None, |_, _| panic!("frontend panic"))
            .expect_err("the frontend panic must be returned");
        assert!(error.to_string().contains("frontend panic"));
    }

    #[test]
    fn a_frontend_receives_the_requested_mode() {
        let (_sender, receiver) = unbounded();
        let mut seen = None;
        let result = run_frontend(receiver, Some(Platform::Switch), |_, mode| {
            seen = mode;
            Ok(())
        });
        assert!(result.is_ok());
        assert_eq!(seen, Some(Platform::Switch));
    }

    #[test]
    fn a_replacement_marker_is_consumed_when_read() {
        let mut removed = false;
        let replacement = consume_replacement_marker_with(Some(OsString::from("1")), || {
            removed = true;
        });
        assert!(replacement);
        assert!(removed);

        let mut removed = false;
        let replacement = consume_replacement_marker_with(Some(OsString::from("invalid")), || {
            removed = true;
        });
        assert!(!replacement);
        assert!(
            removed,
            "an invalid marker must not leak into child processes"
        );
    }

    #[test]
    fn a_pre_frontend_failure_is_reported_visibly() {
        let mut displayed = None;
        let error = finish_gui(
            Err(anyhow_ext::anyhow!("early startup failure")),
            |message| displayed = Some(message.to_owned()),
        )
        .expect_err("the startup failure must be returned");

        assert!(error.to_string().contains("early startup failure"));
        assert!(
            displayed
                .as_deref()
                .is_some_and(|message| message.contains("early startup failure"))
        );
    }

    #[test]
    fn an_absolute_mod_path_is_preserved_canonically() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let path = directory.path().join("mod.zip");
        fs_err::write(&path, b"mod").expect("write the mod fixture");
        let absolute = path.to_string_lossy().into_owned();

        let message = initial_message(Some(&absolute), Path::new("unused"))
            .expect("classify the mod path")
            .expect("create an IPC message");
        let IpcMessage::OpenMod(canonical) = message else {
            panic!("the message must open a mod");
        };
        assert_eq!(
            canonical,
            fs_err::canonicalize(&path).expect("canonicalize the fixture")
        );
    }
}
