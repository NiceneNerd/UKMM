# Stage 0 spike — GPUI Kit feasibility results

Date: 2026-11-21
Plan: `/home/nn/.opencode/plan/gpui-frontend-replacement.md` (stage 0)
Target framework: `gpui-kit = "=0.10.0"`

## Verdict

**Stage 0 passes.** There is no hard "no" on items 3, 4 or 5 — the three that
would have stopped the plan. The two findings that change the plan are the
`freetype` `links` conflict (§5.1) and the shape of GPUI's font fallback API
(§5.2); both have cheap mitigations.

| # | Question | Verdict | Evidence |
|---|---|---|---|
| 1 | `gpui-kit = "=0.10.0"` builds and opens a window | **yes on Linux**; macOS/Windows not verified here | native run, screenshot |
| 2 | `rfd::AsyncFileDialog` does not deadlock the dispatcher | **yes** | native run resolved with a path; headless dispatcher test |
| 3 | `flume` → `cx.spawn` → entity update, no polling | **yes** | `session_events_arrive_without_a_frame_poll` |
| 4 | `DataTable` rows host `on_drag`/`on_drop`, drop names the row | **yes** | `data_table_rows_can_be_dragged_onto_each_other` |
| 5 | Window-level drop yields `ExternalPaths` | **yes** | `dropping_files_on_the_window_yields_their_paths` |
| 6 | `TextView` renders Markdown | **yes** | `markdown_renders_the_document_text`, screenshot |
| 7 | Eight Noto faces register and shape CJK | **yes, with an API change** | native screenshot; §5.2 |
| 8 | Does GPUI install a `tracing` subscriber? | **no** — the app owns logging | source audit; §5.3 |
| 9 | `DockAreaState` round-trips through serde | **yes** | `dock_area_state_round_trips_through_json` |
| 10 | Release binary size and cold start vs. eframe | **no regression** | §5 |
| 11 | Two `[[bin]]` with `required-features` + cargo-dist | **yes, with a required flag** | §5.4 |
| 12 | System UI font without native dependencies | **yes** | `the_system_ui_font_can_be_found_without_native_dependencies` |

The spike itself is throwaway code kept at `examples/gpui-spike` until stage 7;
it is a separate Cargo workspace on purpose (§5.1).

## 1. Environment

| | |
|---|---|
| Machine | Linux x86_64, Cosmic desktop (X11 `:1` via Xwayland, Wayland `wayland-1`) |
| GPU | NVIDIA GeForce GTX 1070, driver 580.178.04 (Vulkan); `llvmpipe` also present as a software Vulkan adapter |
| Toolchain | stable rustc/cargo 1.100.0 |
| Display server | X11 (GPUI chose the X11 backend when `WAYLAND_DISPLAY` was unset) |

`RUST_LOG=info` on the native run records the graphics backend GPUI picked:

```
[INFO gpui_wgpu::wgpu_context] Found 3 GPU adapter(s):
[INFO gpui_wgpu::wgpu_context]   - NVIDIA GeForce GTX 1070 (vendor=0x10de, device=0x1b81, backend=Vulkan, type=DiscreteGpu)
[INFO gpui_wgpu::wgpu_context]   - NVIDIA GeForce GTX 1070/PCIe/SSE2 (vendor=0x10de, device=0x0000, backend=Gl, type=Other)
[INFO gpui_wgpu::wgpu_context]   - llvmpipe (LLVM 20.1.2, 256 bits) (vendor=0x10005, device=0x0000, backend=Vulkan, type=Cpu)
[INFO gpui_wgpu::wgpu_context] Selected GPU adapter: "NVIDIA GeForce GTX 1070" (Vulkan)
```

Two consequences for the plan:

- Vulkan is confirmed as the Linux rendering path, so the "Vulkan is a hard
  requirement" decision stands and `ukmm-legacy` remains the fallback.
- A software Vulkan adapter (`llvmpipe`) is enumerated, so a CI box without a
  GPU can still run the app (slowly) — the headless test harness does not need
  a GPU at all.

## 2. How to reproduce

The spike is a standalone workspace, so it does not touch the root lockfile:

```sh
cd examples/gpui-spike
cargo test          # 9 headless tests, 1 ignored (opens a real file chooser)
cargo run           # the native app: table + markdown + CJK + file dialog
```

The native app opens a real X11 window with a `DataTable`, a Markdown
`TextView`, a CJK line, and a button that opens the `rfd` file chooser. It also
prints the font families the text system knows.

Headless test list (`tests/spike.rs`):

| Test | Question |
|---|---|
| `session_events_arrive_without_a_frame_poll` | 3 |
| `data_table_rows_can_be_dragged_onto_each_other` | 4 |
| `a_row_ignores_a_drop_of_a_foreign_payload_type` | 4 (negative case) |
| `dropping_files_on_the_window_yields_their_paths` | 5 |
| `markdown_renders_the_document_text` | 6 |
| `the_bundled_noto_faces_are_valid_and_named_as_expected` | 7 (font files) |
| `dock_area_state_round_trips_through_json` | 9 |
| `the_dispatcher_keeps_running_while_a_future_is_pending` | 2 (dispatcher half) |
| `the_system_ui_font_can_be_found_without_native_dependencies` | 12 |
| `the_async_file_dialog_does_not_block_the_dispatcher` (ignored) | 2 (dialog half) |

## 3. What each probe established

### 3.1 Window and rendering (item 1)

`gpui_kit::application().run(|cx| { gpui_kit::init(cx); gpui_kit::open_window(WindowOptions::default(), cx, ..) })`
opens a window that renders a `DataTable` (8 rows, 2 sortable columns), a
Markdown document (heading, list, code fence, table), a button, and plain text.
Screenshots taken through `import -window <id>` show all of it painted.

`open_window` returns `(AnyWindowHandle, Entity<V>)` and wraps the content in
`base::Root`, which is where the theme, the rem size (font scale), and the
notification layer come from.

macOS and Windows were not verified: this machine is Linux-only. The plan's
stage 6 CI must build and smoke-test both.

### 3.2 File dialog (item 2)

`rfd::AsyncFileDialog` is used unchanged. On the native run the chooser opened
through the XDG portal and resolved with a path while the UI kept rendering
(the status line updated to `picked /…/vault-handoff.zip` in the same frame
stream), so the GPUI dispatcher is not blocked.

The headless test is `#[ignore]`d on purpose: it opens a real chooser window
that nobody can answer on CI. The dispatcher half of the question is covered by
`the_dispatcher_keeps_running_while_a_future_is_pending`, which asserts that
timers keep firing while a future is pending.

`rfd`'s async API reports "cancelled" and "failed" the same way (a `None`), so
the frontend cannot distinguish them; the current EGUI code has the same
limitation, so this is parity, not a regression.

### 3.3 Event bridge (item 3)

`flume::Receiver::recv_async()` inside `cx.spawn(async move |weak, cx| { .. })`
delivers a value to the entity and triggers a re-render with no frame polling.
The probe asserts the value arrives within the wait window.

This is the foundation of the plan's `Intent` channel (§3.4 of the plan).

### 3.4 DataTable drag and drop (item 4)

`TableDelegate::render_tr(&mut self, row_ix, window, cx) -> Stateful<Div>`
returns a stateful row, so a row can host:

```rust
div()
    .id(("mod-row", row.0))
    .on_drag(row, |row: &RowId, _offset, _window, cx| cx.new(|_| DragPreview { .. }))
    .drag_over::<RowId>(|style, _row, _window, _cx| style)
    .on_drop(cx.listener(move |_delegate, dragged: &RowId, _window, _cx| { .. }))
```

The headless test drags row 1 onto row 4 and asserts exactly one drop was
recorded, naming both the dragged row and the row it landed on. A second test
drops an `ExternalPaths` payload on the table and asserts the row handler did
**not** fire — the payload type is what selects the handler, so a file drop can
never be mistaken for a reorder.

Answers for the plan's §5.4:

- The payload carries the row's identity (`ModId` in UKMM), not its display
  index, so sorting and filtering do not break the reorder.
- The drop handler knows which row it landed on, so the "drop-Y maps to a
  load-order index" step is `load_index_of(&snap.entries, hovered_row)` — no
  hit-testing needed.
- `drag_over::<T>` is the per-row hover hook the 2px drop indicator is drawn
  from.
- `on_drag`'s preview is a normal `Render` entity, so the drag card can show
  the mod name.

### 3.5 File drop (item 5)

A window-level `on_drop(cx.listener(move |view, paths: &ExternalPaths, ..|))`
receives the dropped paths. The headless test dispatches `FileDropEvent::Entered`
followed by `FileDropEvent::Submit` and asserts the paths arrive.

Both the single-file and the multi-file flows in UKMM are therefore reachable;
the multi-file case needs one more assertion in stage 3.

### 3.6 Markdown (item 6)

`gpui_kit::component::text::TextView::markdown(id, source)` renders the
document. The headless test asserts the document text appears in the painted
text snapshots; the native screenshot shows the heading, the bullet list with
emphasis, and the Markdown table.

`TextView` is state-free in this form. The plan's API mapping mentions
`gpui_base::text::state::TextViewState` for the interactive variant; the
state-free constructor is enough for UKMM's two call sites (mod description and
changelog).

### 3.7 Fonts (item 7)

`cx.text_system().add_fonts(Vec<Cow<'static, [u8]>>)` accepts the eight Noto
faces and succeeds before the first frame. The text system then reports the
families by name, and the native run shapes `日本語 한국어 中文 — こんにちは世界`
correctly (see the screenshot: real glyphs, no tofu).

The API differs from egui in one important way — see §5.2.

### 3.8 Dock state (item 9)

`DockAreaState` derives `Serialize`/`Deserialize`. A layout with a centre
panel, a left dock and a closed bottom dock round-trips through
`serde_json::to_string_pretty` / `from_str` byte-for-byte equal to the input
struct, and the JSON carries `"version": 3` and the panel names.

So `ui-gpui.json` can hold `DockAreaState` directly.

### 3.9 System UI font (item 12)

`fontdb 0.16` finds the desktop UI font (regular and bold) with
`db.load_system_fonts()` + `db.query(..)` + `db.with_face_data(..)`, with no
native dependency of its own. This is the replacement for `font-loader` (§5.1).

## 4. Size and cold start (item 10)

Release builds, same machine, same profile (`release`, thin LTO via
`profile.dist`):

| Binary | Raw | Stripped |
|---|---|---|
| `gpui-spike` (GPUI Kit + assets + the eight Noto faces + rfd) | 101.3 MB | 86.0 MB |
| `ukmm` (current eframe frontend, same fonts) | 93.1 MB | 79.6 MB |

GPUI Kit's whole stack costs about 6.4 MB more than the EGUI stack it
replaces, on top of the fonts both ship. The icon catalogue
(`gpui-kit-assets`, 7.3 MB on disk) is linked in wholesale; the plan already
limits it to the icons UKMM uses.

Cold start, measured as the time from process launch to a mapped, sized X11
window (three runs each):

| Binary | Runs |
|---|---|
| `gpui-spike` (release) | 533 ms, 505 ms, 591 ms |
| `ukmm` (eframe, release) | 804 ms, 741 ms, 730 ms |

The spike is a much smaller app than UKMM, so this is not a like-for-like
comparison — it does show that the framework itself is not the slow part, and
that GPUI's window appears no later than eframe's.

## 5. Items that changed the plan

### 5.1 The `freetype` `links` conflict (new stage 1 gate)

`gpui-kit` cannot be added to the root workspace while `uk-ui` depends on
`font-loader 0.11`. Reproduced verbatim:

```
error: failed to select a version for `freetype-sys`.
    ... required by package `servo-fontconfig-sys v5.0.0`
    ... which satisfies dependency `font-loader v0.11.0`
versions that meet the requirements `^0.10.0` are: 0.10.0

package `freetype-sys` links to the native library `freetype`, but it conflicts
with a previous package which links to `freetype` as well:
package `freetype-sys v0.20.0`
    ... which satisfies dependency `font-kit = "^0.14.1-zed"`
    ... which satisfies dependency `gpui-pre-wgpu v0.3.12`
```

Cargo allows only one crate with `links = "freetype"` in a graph, and the two
crates disagree on the version (0.10 vs 0.20).

**Mitigation (verified):** replacing `font-loader 0.11` with `fontdb 0.16`
resolves the graph with a single `freetype-sys 0.20.1`. `font-loader` is used
in exactly one place — `crates/uk-ui/src/lib.rs::load_fonts`, which looks up the
desktop UI font by family name — and `fontdb` does that job (probe 12).

Until that swap lands, the spike lives in `examples/gpui-spike` as its own
workspace and the root `Cargo.toml` excludes it.

### 5.2 GPUI font fallback is per-family, not per-codepoint

egui picks a fallback face per codepoint from a font *stack*
(`["NotoSC", "NotoKR", "NotoJP", "Noto", "System"]`). GPUI resolves an explicit
fallback *chain* per font family:

```rust
Font {
    fallbacks: Some(FontFallbacks::from_fonts(vec![
        "Noto Sans JP".into(),
        "Noto Sans KR".into(),
        "Noto Sans SC".into(),
    ])),
    ..font("Noto Sans")
}
```

The plan's §5.3 has to be rewritten accordingly: UKMM's UI font is "Noto Sans"
with the JP/KR/SC faces as fallbacks, and the system UI font is a separate
family with its own chain. The spike's `src/cjk.rs` is the reference
implementation, and the CJK line in the native screenshot is the proof.

### 5.3 GPUI Kit installs no logging subscriber

A source audit of `gpui-kit`, `gpui-base`, `gpui-component` and `gpui-pre`
finds no `tracing_subscriber` and no `set_global_default`: the application
owns logging.

Two details matter for UKMM:

- `gpui-base` emits `tracing::warn!` (unsupported Markdown tags, clipboard
  read failures, dock normalization). Without a subscriber those warnings are
  dropped.
- The `tracing` crate's `log` feature is enabled in this dependency graph (by
  `polling`), so tracing events are forwarded to the `log` facade. Installing
  only `env_logger` already shows them — but that is a transitive accident, not
  a contract.

**Mitigation:** the GPUI frontend installs a `tracing` subscriber itself and
bridges `log` → `tracing` with `tracing-log::LogTracer`, so the domain crates
keep using `log` unchanged and both facades end up in the same place. UKMM's
existing `env_logger` setup can stay for the legacy binary.

### 5.4 cargo-dist needs both features enabled

`[workspace.metadata.dist]` accepts a `features` key
(`features = ["gui-gpui", "gui-egui"]`), which cargo-dist 0.31.0 passes to
`cargo build`. This is required, not optional: with only one of the two
features enabled, cargo-dist's build fails with

```
× failed to find bin app for path+file:///…#0.1.0
  help: did the above build fail?
```

because the other binary's `required-features` are not satisfied and cargo
silently skips it.

With both features enabled, the plan's artifact layout holds: one tarball
containing `ukmm` and `ukmm-legacy`.

## 6. Still open

- **macOS and Windows.** Neither was built here. Stage 1 must at least compile
  `gpui-kit` for both targets; stage 6 must run the window, the `rfd` dialog
  and the CJK text on them.
- **Wayland.** The native run used the X11 backend. The Wayland path needs a
  compositor that supports the `wlr-screencopy` protocol for screenshots, which
  this session's compositor does not.
- **IME, HiDPI, notifications.** Not probed.
- **`log` vs `tracing` in the UKMM crates.** The bridge is specified but not
  implemented yet; it belongs to stage 1.

## 7. Cleanup

`examples/gpui-spike` is throwaway. It is deleted in stage 7, together with the
root `Cargo.toml` `exclude` entry, once `uk-gpui` carries the same coverage as
real UI tests.
