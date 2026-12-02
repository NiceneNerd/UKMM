//! The application log panel.
//!
//! [`LogUi`] owns the panel's filters and renders the process-wide
//! [`LOG_BUFFER`]. The buffer's wake-up channel keeps the panel current
//! without polling, while the bounded copy in the entity makes rendering and
//! clipboard access independent of the logging thread.

use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, Entity, FollowMode, Half, Hsla,
    IntoElement, ListAlignment, ListState, Render, Subscription, Task, TestSupportExt, Window,
    component::{
        button::Button,
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        theme::Theme,
    },
    div, list,
    prelude::*,
    px,
};

use crate::{
    design,
    localization::{Localizer, format_message},
    logging::{LOG_BUFFER, LogLine},
};

/// The width of the timestamp column. The timestamp format is
/// `YYYY-MM-DD HH:MM:SS` (19 mono characters), so 160 px fits it exactly at
/// the row's 12.5 px font; the cell also truncates as a safety net.
const TIME_WIDTH: f32 = 160.;

/// The width of the level column.
const LEVEL_WIDTH: f32 = 56.;

/// The width of the target column.
const TARGET_WIDTH: f32 = 180.;

/// The line height of one log row, shared by the fixed columns so their first
/// line aligns with the first wrapped line of the message.
const LINE_HEIGHT: f32 = 18.;

/// A log severity that can be enabled or disabled in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    /// An error record.
    Error,
    /// A warning record.
    Warn,
    /// An informational record.
    Info,
    /// A debug record.
    Debug,
    /// A trace record.
    Trace,
}

impl LogLevel {
    /// Every severity, in descending order of importance.
    pub const ALL: [Self; 5] = [
        Self::Error,
        Self::Warn,
        Self::Info,
        Self::Debug,
        Self::Trace,
    ];

    /// The localization key for the short label shown beside a filter checkbox.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Error => "Log_Error",
            Self::Warn => "Log_Warn",
            Self::Info => "Log_Info",
            Self::Debug => "Log_Debug",
            Self::Trace => "Log_Trace",
        }
    }

    /// The stable test ID of this severity's filter checkbox.
    const fn toggle_id(self) -> &'static str {
        match self {
            Self::Error => "log-error-toggle",
            Self::Warn => "log-warn-toggle",
            Self::Info => "log-info-toggle",
            Self::Debug => "log-debug-toggle",
            Self::Trace => "log-trace-toggle",
        }
    }

    /// Maps a stored level name to a severity.
    fn from_line(line: &LogLine) -> Option<Self> {
        if line.level.eq_ignore_ascii_case("ERROR") {
            Some(Self::Error)
        } else if line.level.eq_ignore_ascii_case("WARN") {
            Some(Self::Warn)
        } else if line.level.eq_ignore_ascii_case("INFO") {
            Some(Self::Info)
        } else if line.level.eq_ignore_ascii_case("DEBUG") {
            Some(Self::Debug)
        } else if line.level.eq_ignore_ascii_case("TRACE") {
            Some(Self::Trace)
        } else {
            None
        }
    }
}

/// The enabled state of each severity filter.
#[derive(Debug, Clone, Copy)]
struct LevelFilters {
    error: bool,
    warn:  bool,
    info:  bool,
    debug: bool,
    trace: bool,
}

impl Default for LevelFilters {
    fn default() -> Self {
        Self {
            error: true,
            warn:  true,
            info:  true,
            debug: false,
            trace: false,
        }
    }
}

impl LevelFilters {
    /// Whether a severity is enabled.
    fn is_enabled(self, level: LogLevel) -> bool {
        match level {
            LogLevel::Error => self.error,
            LogLevel::Warn => self.warn,
            LogLevel::Info => self.info,
            LogLevel::Debug => self.debug,
            LogLevel::Trace => self.trace,
        }
    }

    /// Changes whether a severity is enabled.
    fn set_enabled(&mut self, level: LogLevel, enabled: bool) {
        match level {
            LogLevel::Error => self.error = enabled,
            LogLevel::Warn => self.warn = enabled,
            LogLevel::Info => self.info = enabled,
            LogLevel::Debug => self.debug = enabled,
            LogLevel::Trace => self.trace = enabled,
        }
    }
}

/// Counts for the records currently visible in the panel.
///
/// The per-level counts and [`total`](Self::total) describe the filtered rows.
/// [`buffered`](Self::buffered) is the number of records still held by the
/// in-memory buffer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogCounts {
    /// Visible error records.
    pub error:    usize,
    /// Visible warning records.
    pub warn:     usize,
    /// Visible informational records.
    pub info:     usize,
    /// Visible debug records.
    pub debug:    usize,
    /// Visible trace records.
    pub trace:    usize,
    /// All records that pass the filters.
    pub total:    usize,
    /// All records in the in-memory buffer.
    pub buffered: usize,
}

impl LogCounts {
    /// Counts the visible rows and includes the buffer's total size.
    fn from_lines(lines: &[LogLine], buffered: usize) -> Self {
        let mut counts = Self {
            total: lines.len(),
            buffered,
            ..Self::default()
        };
        for line in lines {
            match LogLevel::from_line(line) {
                Some(LogLevel::Error) => counts.error += 1,
                Some(LogLevel::Warn) => counts.warn += 1,
                Some(LogLevel::Info) => counts.info += 1,
                Some(LogLevel::Debug) => counts.debug += 1,
                Some(LogLevel::Trace) => counts.trace += 1,
                None => {}
            }
        }
        counts
    }
}

/// The Log panel's frontend state.
pub struct LogUi {
    /// The localized strings shared with the workbench.
    localizer: Entity<Localizer>,
    /// The latest copy of the process-wide log buffer.
    lines: Vec<LogLine>,
    /// The editable target filter.
    target_filter: Entity<InputState>,
    /// The editable message filter.
    message_filter: Entity<InputState>,
    /// The current target query.
    target_query: String,
    /// The current message query.
    message_query: String,
    /// The enabled severity filters.
    levels: LevelFilters,
    /// The virtualized list's state; rows are variable-height because
    /// messages wrap.
    list_state: ListState,
    /// The item count the list state was last told about.
    listed: usize,
    /// Wakes the panel when the log buffer changes.
    _log_task: Task<()>,
    /// Keeps the input and localization observers alive.
    _subscriptions: Vec<Subscription>,
}

impl LogUi {
    /// Builds the Log panel around the process-wide log buffer.
    pub fn new(localizer: Entity<Localizer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target_placeholder = localizer.read(cx).get("Log_Target");
        let message_placeholder = localizer.read(cx).get("Log_Message");
        let target_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(target_placeholder.clone()));
        let message_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(message_placeholder.clone()));

        let target_subscription = cx.subscribe(&target_filter, |this, input, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.target_query = input.read(cx).value().to_string();
            cx.notify();
        });
        let message_subscription = cx.subscribe(&message_filter, |this, input, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.message_query = input.read(cx).value().to_string();
            cx.notify();
        });
        let localizer_observer = cx.observe(&localizer, |_, _, cx| cx.notify());

        let records = LOG_BUFFER.subscribe();
        let log_task = cx.spawn(async move |weak, cx| {
            while records.recv_async().await.is_ok() {
                let Ok(()) = weak.update(cx, |this, cx| this.refresh(cx)) else {
                    break;
                };
            }
        });

        let list_state = ListState::new(0, ListAlignment::Top, px(600.));
        // A log reads like a chat tail: follow new records while at the bottom.
        list_state.set_follow_mode(FollowMode::Tail);

        Self {
            localizer,
            lines: LOG_BUFFER.lines(),
            target_filter,
            message_filter,
            target_query: String::new(),
            message_query: String::new(),
            levels: LevelFilters::default(),
            list_state,
            listed: 0,
            _log_task: log_task,
            _subscriptions: vec![
                target_subscription,
                message_subscription,
                localizer_observer,
            ],
        }
    }

    /// Keeps the virtualized list's item count in sync with the visible rows.
    ///
    /// Appends splice in unmeasured items at the end; anything else (filters
    /// changed, buffer cleared) resets the measurement tree. Rows render by
    /// index every frame, so content changes need no notification — only the
    /// count does.
    fn sync_list_state(&mut self, count: usize) {
        if count == self.listed {
            return;
        }
        if count > self.listed {
            self.list_state
                .splice(self.listed..self.listed, count - self.listed);
        } else {
            self.list_state.reset(count);
        }
        self.listed = count;
    }

    /// The latest records read from the in-memory buffer.
    pub fn lines(&self) -> &[LogLine] {
        &self.lines
    }

    /// The records that pass all level and text filters.
    pub fn visible_lines(&self) -> Vec<LogLine> {
        let target_query = self.target_query.to_lowercase();
        let message_query = self.message_query.to_lowercase();

        self.lines
            .iter()
            .filter(|line| {
                let level_enabled =
                    LogLevel::from_line(line).is_none_or(|level| self.levels.is_enabled(level));
                let target_matches =
                    target_query.is_empty() || line.target.to_lowercase().contains(&target_query);
                let message_matches = message_query.is_empty()
                    || line.message.to_lowercase().contains(&message_query);
                level_enabled && target_matches && message_matches
            })
            .cloned()
            .collect()
    }

    /// Counts for the visible rows and the complete in-memory buffer.
    pub fn counts(&self) -> LogCounts {
        LogCounts::from_lines(&self.visible_lines(), self.lines.len())
    }

    /// The visible records formatted as plain text.
    pub fn visible_text(&self) -> String {
        self.visible_lines()
            .iter()
            .map(format_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Every buffered record, formatted for export.
    pub fn all_text(&self) -> String {
        self.lines
            .iter()
            .map(format_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Copies every buffered record to the system clipboard.
    ///
    /// The legacy logger exports the complete buffer, not only the records
    /// currently passing the on-screen filters.
    pub fn copy_all(&self, cx: &App) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.all_text()));
    }

    /// Whether a severity is enabled.
    pub fn is_level_enabled(&self, level: LogLevel) -> bool {
        self.levels.is_enabled(level)
    }

    /// Enables or disables a severity filter.
    pub fn set_level_enabled(&mut self, level: LogLevel, enabled: bool, cx: &mut Context<Self>) {
        if self.levels.is_enabled(level) == enabled {
            return;
        }
        self.levels.set_enabled(level, enabled);
        cx.notify();
    }

    /// Replaces the target filter and its visible input value.
    pub fn set_target_filter(
        &mut self,
        value: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = value.into();
        if self.target_query == value {
            return;
        }
        self.target_query = value.clone();
        self.target_filter
            .update(cx, |input, cx| input.set_value(value, window, cx));
        cx.notify();
    }

    /// Replaces the message filter and its visible input value.
    pub fn set_message_filter(
        &mut self,
        value: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = value.into();
        if self.message_query == value {
            return;
        }
        self.message_query = value.clone();
        self.message_filter
            .update(cx, |input, cx| input.set_value(value, window, cx));
        cx.notify();
    }

    /// Clears the in-memory records and the panel's copy of them.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        LOG_BUFFER.clear();
        self.lines = LOG_BUFFER.lines();
        cx.notify();
    }

    /// Reloads the panel's records from the in-memory buffer.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.lines = LOG_BUFFER.lines();
        cx.notify();
    }

    /// Renders the severity checkboxes.
    fn render_level_filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = cx.entity();
        let localizer = self.localizer.read(cx);
        div()
            .id("log-level-filters")
            .test_support()
            .flex()
            .items_center()
            .gap_3()
            .children(LogLevel::ALL.into_iter().map(|level| {
                let panel = panel.clone();
                Checkbox::new(level.toggle_id())
                    .label(localizer.get(level.label_key()))
                    .checked(self.levels.is_enabled(level))
                    .on_change(move |checked, _, cx| {
                        panel.update(cx, |this, cx| {
                            this.set_level_enabled(level, *checked, cx);
                        });
                    })
            }))
    }

    /// Renders the one-line toolbar: counts, severity filters, text filters,
    /// and the Copy/Clear actions.
    fn render_toolbar(&self, counts: LogCounts, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let panel = cx.entity();
        let copy_panel = panel.clone();
        let clear_panel = panel.clone();
        let localizer = self.localizer.read(cx);
        let copy_label = localizer.get("Generic_Copy");
        let clear_label = localizer.get("Log_Clear");
        let target_filter_label = localizer.get("Log_Target_Filter");
        let message_filter_label = localizer.get("Log_Message_Filter");
        let summary = format_message(localizer.get("Log_Counts"), &[
            ("visible", counts.total.to_string()),
            ("buffered", counts.buffered.to_string()),
            ("error", localizer.get("Log_Error").to_string()),
            ("error_count", counts.error.to_string()),
            ("warn", localizer.get("Log_Warn").to_string()),
            ("warn_count", counts.warn.to_string()),
            ("info", localizer.get("Log_Info").to_string()),
            ("info_count", counts.info.to_string()),
            ("debug", localizer.get("Log_Debug").to_string()),
            ("debug_count", counts.debug.to_string()),
            ("trace", localizer.get("Log_Trace").to_string()),
            ("trace_count", counts.trace.to_string()),
        ]);

        design::command_bar(&ui)
            .id("log-toolbar")
            .test_support()
            .w_full()
            .min_h(px(40.))
            .px_3()
            .py_1()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .child(
                div()
                    .id("log-counts")
                    .test_support()
                    .flex_shrink_0()
                    .font(gpui_kit::font("Noto Sans Mono"))
                    .text_size(px(12.))
                    .text_color(ui.muted_foreground)
                    .truncate()
                    .child(summary),
            )
            .child(self.render_level_filters(cx))
            .child(
                Input::new(&self.target_filter)
                    .id("log-target-filter")
                    .w(px(160.))
                    .h(px(28.))
                    .aria_label(target_filter_label)
                    .cleanable(true),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.message_filter)
                        .id("log-message-filter")
                        .w_full()
                        .h(px(28.))
                        .aria_label(message_filter_label)
                        .cleanable(true),
                ),
            )
            .child(
                Button::new("log-copy")
                    .label(copy_label)
                    .compact()
                    .on_click(move |_, _, cx| {
                        copy_panel.update(cx, |this, cx| this.copy_all(cx));
                    }),
            )
            .child(
                Button::new("log-clear")
                    .label(clear_label)
                    .compact()
                    .on_click(move |_, _, cx| {
                        clear_panel.update(cx, |this, cx| this.clear(cx));
                    }),
            )
    }

    /// Renders the table headings.
    fn render_header(&self, cx: &App) -> impl IntoElement {
        let theme = Theme::global(cx);
        let localizer = self.localizer.read(cx);
        let time = localizer.get("Log_Time");
        let level = localizer.get("Log_Level");
        let target = localizer.get("Log_Target");
        let message = localizer.get("Log_Message");
        div()
            .id("log-header")
            .test_support()
            .w_full()
            .min_h(px(26.))
            .px_3()
            .bg(theme.secondary)
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .text_size(px(12.))
            .font_weight(gpui_kit::FontWeight::BOLD)
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .w(px(TIME_WIDTH))
                    .flex_shrink_0()
                    .truncate()
                    .child(time),
            )
            .child(div().w(px(LEVEL_WIDTH)).flex_shrink_0().child(level))
            .child(
                div()
                    .w(px(TARGET_WIDTH))
                    .flex_shrink_0()
                    .truncate()
                    .child(target),
            )
            .child(div().flex_1().min_w_0().truncate().child(message))
    }
}

impl Render for LogUi {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible_lines();
        let counts = LogCounts::from_lines(&visible, self.lines.len());
        self.sync_list_state(visible.len());
        let list: AnyElement = if visible.is_empty() {
            let theme = Theme::global(cx);
            div()
                .id("log-empty")
                .test_support()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(self.localizer.read(cx).get("Log_NoRecords"))
                .into_any_element()
        } else {
            let lines = visible.clone();
            let list_state = self.list_state.clone();
            div()
                .id("log-list")
                .test_support()
                .size_full()
                .child(
                    list(list_state, move |index, _, cx| {
                        let theme = Theme::global(cx);
                        let Some(line) = lines.get(index).cloned() else {
                            return div().into_any_element();
                        };
                        let color = level_color(&line, theme);
                        render_row(line, index, color, theme.muted_foreground, theme.radius)
                            .into_any_element()
                    })
                    .size_full(),
                )
                .into_any_element()
        };

        div()
            .id("log-panel")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_toolbar(counts, cx))
            .child(self.render_header(cx))
            .child(
                div()
                    .id("log-list-container")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(list),
            )
    }
}

/// Formats one record for the clipboard.
fn format_line(line: &LogLine) -> String {
    format!(
        "[{}] {:5} {}: {}",
        line.time, line.level, line.target, line.message
    )
}

/// The color used for a record's level.
fn level_color(line: &LogLine, theme: &Theme) -> Hsla {
    match LogLevel::from_line(line) {
        Some(LogLevel::Error) => theme.danger,
        Some(LogLevel::Warn) => theme.warning,
        Some(LogLevel::Info) => theme.accent,
        Some(LogLevel::Debug) | Some(LogLevel::Trace) | None => theme.muted_foreground,
    }
}

/// Renders one virtualized log row.
///
/// Rows are variable-height: the message wraps inside the flexible last
/// column, so multi-line records (stack traces, dumped manifests) render in
/// full instead of being clipped to one line. The fixed columns truncate and
/// align with the first message line. Clicking a row copies its full text.
fn render_row(
    line: LogLine,
    index: usize,
    level_color: Hsla,
    muted_color: Hsla,
    radius: gpui_kit::Pixels,
) -> impl IntoElement {
    let target = if line.target.is_empty() {
        "—".to_string()
    } else {
        line.target.clone()
    };
    let accessible_label = format!(
        "{} {} {} {}",
        line.time, line.level, line.target, line.message
    );
    let copy_text = format_line(&line);

    div().id(("log-row-frame", index)).w_full().child(
        div()
            .id("log-row")
            .test_support()
            .aria_label(accessible_label)
            .w_full()
            .px_2()
            .py_1()
            .flex()
            .items_start()
            .gap_2()
            .font(gpui_kit::font("Noto Sans Mono"))
            .text_size(px(12.5))
            .line_height(px(LINE_HEIGHT))
            .cursor_pointer()
            .hover(|style| style.bg(muted_color.alpha(0.08)))
            .on_click(move |_: &ClickEvent, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
            })
            .child(
                div()
                    .w(px(TIME_WIDTH))
                    .flex_shrink_0()
                    .truncate()
                    .line_height(px(LINE_HEIGHT))
                    .text_color(muted_color)
                    .child(line.time),
            )
            .child(
                div()
                    .w(px(LEVEL_WIDTH))
                    .flex_shrink_0()
                    .h(px(LINE_HEIGHT))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .rounded(radius.half())
                            .bg(level_color.alpha(0.12))
                            .px_1()
                            .text_color(level_color)
                            .child(line.level),
                    ),
            )
            .child(
                div()
                    .w(px(TARGET_WIDTH))
                    .flex_shrink_0()
                    .truncate()
                    .line_height(px(LINE_HEIGHT))
                    .child(target),
            )
            .child(div().flex_1().min_w_0().child(line.message)),
    )
}
