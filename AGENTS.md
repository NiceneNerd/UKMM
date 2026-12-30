# AGENTS.md — U-King Mod Manager (UKMM)

## AI agents are read-only advisors

**AI agents in this repository advise. They do not write or change code.** This
rule overrides everything else in this file and applies even when a task asks for
an implementation.

Agents may:

- read and search files and Git history;
- explain code, review diffs, diagnose bugs, and plan changes;
- include short illustrative snippets in replies for the contributor to adapt;
- run checks that leave tracked files untouched: `git log`/`show`/`diff`,
  `cargo tree --locked`, `cargo check --locked`, `cargo clippy --locked`,
  `cargo test --locked`, `cargo +nightly fmt --all -- --check`.

Agents must not:

- create, edit, rename, or delete repository files by any means (editor tools,
  shell redirection, scripts, or patches);
- run commands that rewrite files, such as `cargo fmt` without `--check`,
  `cargo clippy --fix`, `cargo add`/`update`/`remove`, or a build with
  `UPDATE_XFLAGS` set;
- change Git or remote state (stage, commit, stash, checkout, reset, push, open
  PRs);
- run UKMM against a real config, dump, or deploy target.

When asked for a change, say that you are read-only, then explain which files and
functions need to change, how, and how to verify the result. If a check would
modify tracked files, give the contributor the command instead of running it.

The rest of this file describes how the code works and what a correct change
requires. Instructions such as "add", "update", or "format" are requirements to
advise on and review against, not actions for agents to perform.

## Project overview

UKMM is a mod manager and merger for *The Legend of Zelda: Breath of the Wild*
(Wii U and Switch) and the successor to BCML. It is licensed
**GPL-3.0-or-later**, with source on GitHub at `NiceneNerd/UKMM`. User
documentation lives in `book/` (mdBook, published to
<https://nicenenerd.github.io/UKMM>). Changes to user-facing behavior need a
`book/` update; releases need a `CHANGELOG.md` update.

There are two lines of development:

- **0.17 (stable)**, tagged `v0.17.3`/`v0.17.4`: only the domain crates and the
  legacy EGUI binary (`src/cli.rs`, `src/gui/`).
- **0.20 ("current line", the working tree)**: adds the application layer
  (`uk-app`, `uk-cli`, `uk-gpui`, `uk-testkit`), Switch NSP/XCI reading, the
  preinstall archive cache, `settings.yml` v2 with per-frontend `ui-*.json`
  state, `UKMM_CONFIG_DIR`, and stricter BNP conversion.

Sections naming `uk-app`, `uk-cli`, or `uk-testkit` describe 0.20. `uk-content`
formats and mergers and the basic mod/deploy layouts apply to both lines. Before
relying on a BNP, RSTB, or settings detail on a 0.17.x branch, check the tag with
`git show v0.17.3:<path>`.

## Repository layout

This is a Cargo workspace. The root package `ukmm` is the binary (edition 2024,
`rust-version` 1.92 in `Cargo.toml`, which overrides older MSRV notes; `uk-gpui`
separately declares Rust 1.100).

```
src/            main.rs (entry: GUI dispatch, mimalloc), lib.rs/startup.rs
                (CLI vs GUI startup, single-instance handoff), ipc.rs
                (authenticated local UDP IPC on 127.0.0.1:6666), gui/ (legacy
                EGUI), logger.rs, bin/ukmm-legacy.rs (EGUI-only binary)
crates/
  uk-content    Pure game-file domain (actors, events, messages, maps…). Entry:
                lib.rs (canonical paths, traits, errors), resource.rs (dispatch
                and MergeableResource enum), util/collections.rs (tombstone
                collections). Standalone tests and fixtures under test/.
  uk-content-derive  BymlData/ParamData derives for simple BYML/AAMP records.
  uk-mod        Mod format: Meta, Manifest, ModReader/ModUnpacker (unpack.rs),
                ModPacker (pack.rs), zstd dictionary (data/zsdic).
  uk-reader     ResourceReader; vanilla file maps (data/filemap_{wiiu,nx}.json);
                unpacked dumps, WUA zarchive, Switch NSP/XCI packages.
  uk-testkit    Test-only fake dumps, mod builders, synthetic Switch packages.
  uk-manager    core::Manager facade; mods, deploy/pending log, settings,
                BNP/legacy conversion (bnp.rs, bnp/), preinstall archive cache.
  uk-util       Shared helpers (YAML, path/result extensions).
  uk-localization  LocLang + string tables; en.json is canonical.
  uk-app        Frontend-agnostic operations and session on top of uk-manager:
                session/ (Command, Event, Snapshot), host/ (args, one-click,
                HTTP, updates, shell, URL scheme), import/ (Cemu, BCML), setup,
                sniff, open, package, profile, options, order, view, apply,
                settings, error, model (core-type re-exports).
  uk-cli        Toolkit-free command-line frontend; COMMAND_COVERAGE table.
  uk-fonts      Shared Noto font payload.
  uk-gpui       GPUI Kit frontend (Vulkan; see uk-gpui/Cargo.toml).
  uk-ui         Legacy EGUI helpers. Re-exports one egui/egui_dock/egui_extras
                version.
```

**Layering rule:** dependencies flow
`uk-content → uk-mod / uk-reader → uk-manager → uk-app`, with `uk-util`,
`uk-localization`, and `uk-cli` as side crates. Only the root binary, `uk-gpui`,
and the legacy `uk-ui` may depend on a GUI toolkit or dialog library; none may
appear in `cargo tree -p uk-app` or any lower crate. CI enforces this by grepping
`cargo tree -p uk-app` for `egui|eframe|rfd|winit|gpui`, and `uk-cli` for those
plus `uk-ui`.

### Where changes belong

- Resource mergers or diff semantics → `uk-content` (`resource.rs`, the type's
  module, and tests).
- Mod ZIP fields, packing, unpacking, mod API checks → `uk-mod`.
- Dump/package reading, vanilla file lookup, endianness → `uk-reader` (dump
  configuration and UI belong in `uk-app::settings` and `setup`).
- BNP logs and BCML 2.x conversion → `uk-manager/src/bnp.rs` and `bnp/*.rs`.
- Profiles, mod install/storage, deployment, pending log, settings →
  `uk-manager` (with `uk-app::settings`/`apply`/`session` for validation and
  orchestration).
- New user actions → `uk-app::session::Command` and its handler, then `uk-cli`
  and each frontend (see the checklist under
  [Application layer](#application-layer-cli-and-frontends)).
- Startup, CLI-vs-GUI dispatch, single-instance IPC → `src/startup.rs`,
  `src/ipc.rs`.
- `bcml:` URL registration and GameBanana one-click download →
  `uk-app/src/host/handlers.rs` and `host/oneclick.rs`.
- Settings validation, dump drafts, output-wipe checks →
  `uk-app/src/settings.rs` (`SettingsDraft`, `PlatformDraft`, `DumpDraft`,
  `SettingsDraft::wipe_needed`).
- Setup checks and probes → `uk-app/src/setup.rs` (`inspect_setup`,
  `probe_platforms`).

## Building

Requirements: Rust 1.92+ (1.100+ for GPUI), a C++17 compiler, and CMake 4+ (C
dependencies such as roead/rstb build with it). Linux needs `libgtk-3-dev` for
EGUI and a Vulkan loader/driver for GPUI; Windows needs NASM.

```sh
cargo build --release      # from repo root
```

CI builds with `cargo +nightly build` and runs
`cargo +nightly test -p uk-content`; PRs also get clippy via clippy-check.
Releases use cargo-dist (`[workspace.metadata.dist]`), and the Windows MSI uses
WiX (`wix/`, `[package.metadata.wix]`). Distribution builds enable `gui-gpui` and
`gui-egui`: `ukmm` uses GPUI whenever `gui-gpui` is enabled, and `ukmm-legacy` is
always EGUI. The default feature set is `gui-egui`. Windows builds embed
`assets/ukmm.ico` with winres (`build.rs`).

## Formatting (nightly rustfmt only)

`rustfmt.toml` uses **unstable features**, so formatting requires nightly. Check
with:

```sh
cargo +nightly fmt --all -- --check
```

Notable settings: max width 100 (the default), also used for comments; one `use`
per crate, grouped std / external / crate; aligned struct field names (see
`uk-manager`); `Foo { x }` and `?` shorthand; edition 2024 style
(`version = "Two"`). Diffs should not reformat untouched files.

## Lints and code conventions

- Library crates (uk-content, uk-manager) start with
  `#![deny(clippy::unwrap_used)]`. **No `unwrap`/`expect`/`panic!` in library
  code**: use `anyhow`/`anyhow_ext` with `.context(...)`, or `thiserror` for
  typed errors (see `uk-content`). If truly unavoidable, scope an `#[allow]` to
  the item and keep the crate-level deny. The GUI (`src/`) is more relaxed but
  should still prefer `Result`.
- Errors: most crates use `anyhow_ext::{Context, Result}`, with context at every
  layer.
- Logging: use the `log` macros. The in-app log only shows targets starting with
  `uk`. GPUI bridges `log` into `tracing`, so startup must not install
  `env_logger` before GPUI initializes logging.
- Preferred types: `parking_lot` locks (not std); `rustc_hash::FxHashMap`, or
  `dashmap` where concurrent; `smartstring` in hot paths; `fs_err as fs`.
  `uk_content::util` also provides Fx `HashMap`/`HashSet` and
  `IndexMap`/`IndexSet` aliases.
- Anything serialized or compared uses deterministic containers (`BTreeMap`,
  `IndexMap`, `SortedDelete*`). Never emit `HashMap` order.
- Persisted formats use Serde, and existing ones (`settings.yml`, `profile.yml`,
  `pending.yml`, `meta.yml`, `ui.json`) must stay compatible. New fields must be
  optional or have `#[serde(default)]`; never rename or remove existing fields.
- `Settings::config_dir()` is process-global (see
  [Deployment](#deployment-profiles-and-state)). Tests must never touch the real
  config; use tempdirs and `Settings::load_from(path)`.
- Localization: new UI strings go in
  `crates/uk-localization/localization/en.json` and are used through
  `.localize()` (`LocString`); other languages fall back to English. Keys are
  grouped by PascalCase prefix (`Settings_*`, `Mod_*`, `Deploy_*`). Each
  frontend calls `LOCALIZATION.write().update_language(&lang)` at startup and on
  language change.

## Domain primer: Breath of the Wild resources

UKMM turns mods into one valid game overlay. The game loads **resources** by
canonical path from SARCs and loose files. UKMM parses the editable ones into
mergeable structures, stores diffs in mod archives, and merges those diffs over a
vanilla base. Background:
<https://zeldamods.org/wiki/Resource_system> and
<https://zeldamods.org/wiki/Help:Resolving_mod_conflicts>.

### Canonical resource paths

- `uk_content::canonicalize` defines resource identity:
  - use `/` separators;
  - strip leading `content/`, `Content/`, `romfs/`, `atmosphere/titles/`,
    `atmosphere/contents/`, and `01007EF00011E000/romfs/`;
  - map Switch DLC paths (`01007EF00011F001/romfs/` and the E001/E002/F002
    variants) and `aoc/...` to the `Aoc/0010/` prefix;
  - drop the Yaz0 marker `s` from the extension (`foo.sbyml` → `foo.byml`).

  Example: `content\Actor\Pack\Enemy_Lizal_Senior.sbactorpack` →
  `Actor/Pack/Enemy_Lizal_Senior.bactorpack`.
- `manifest.yml` lists root game files relative to the content/aoc root, without
  a platform prefix: `Actor/ActorInfo.product.sbyml` and `Pack/Bootup_USen.pack`
  in `content`; `Map/CDungeon/Static.smubin` and `Pack/AocMainField.pack` in
  `aoc`. Nested SARC members are not listed.
- `.s*` extensions mark Yaz0-compressed files on disk. `uk-content` never
  compresses or decompresses; its callers (`uk-reader`, `uk-mod`, `uk-manager`)
  do. RSTB keys use the canonical (uncompressed) path.
- Resource type is selected by path or extension, not just format. For example,
  `.bgparamlist` and `.blifecondition` are both AAMP, while
  `ActorInfo.product.sbyml`, `CookData.sbyml`, `LevelSensor.sbyml`,
  `gamedata.sarc`, and others are matched by file name. Specific matchers must
  precede the generic AAMP/BYML fallbacks (see
  [Resource merging model](#resource-merging-model-uk-content)). See
  <https://zeldamods.org/wiki/Canonical_resource_path>.

### Platforms and endianness

| Platform | Endianness | Content root | DLC root |
|---|---|---|---|
| Wii U | big | `content/` | `aoc/0010/` |
| Switch | little | `01007EF00011E000/romfs/` | `01007EF00011F001/romfs/` |

- Switch title IDs: base `01007EF00011E000`, update `01007EF00011E800`, DLC
  `01007EF00011F001`. Supported game versions are Wii U 1.5.0 and Switch 1.6.0.
- AAMP files are identical across platforms. BYML, SARC, MSBT, and RSTB are
  endian-specific, so `Resource::into_binary(endian)` must handle both. A dump's
  endianness comes from the selected platform setting, not the folder name.
- Dumps: both lines read unpacked directories (`content/` + `update/` + `aoc/`
  for Wii U; RomFS directories for Switch) and Wii U WUA (`ZArchive`). The
  current line adds plain Switch NSP/XCI with `prod.keys`
  (`uk-reader/src/packages.rs`); NSZ, XCZ, and split XCI are unsupported.
- Marker files validate directories: Wii U base
  `Map/MainField/A-1/A-1.00_Clustering.sblwp`, update
  `Actor/Pack/Enemy_Lynel_Dark.sbactorpack`, DLC `Pack/AocMainField.pack`. See
  <https://zeldamods.org/wiki/Help:Dumping_games>.

### Formats UKMM knows

- **SARC family** (`.pack`, `.bactorpack`, `.sbactorpack`, `.ssarc`, `.sarc`,
  `.bfarc`, `.blarc`, `.bmodelsh`, `.stats`, `.stera`, `.genvb`, …): `SARC`
  magic, or a Yaz0 header with `SARC` at offset 0x11.
  - `.bfarc` and `.blarc` merge as file-level maps (`FontArchive`,
    `LayoutArchive`).
  - Other SARCs are container maps (`ResourceData::Sarc(SarcMap)` tracks
    alignment and member names). Members are stored as separate canonical
    resources, and nested ones are addressed `container//member` or
    `container//outer//member`.
  - Some SARC-like files are deliberately not merged as maps (`EXCLUDE_EXTS` =
    `genvb`, `sarc`, `arc`; `tera_resource.*` names).

  See <https://zeldamods.org/wiki/SARC>.
- **AAMP** (`ParameterIO`/`ParameterList`/`ParameterObject`: actor params,
  `normal.bwinfo`, `system.bchmres`, …). Keys are CRC32 hashes; use
  `ParameterExt::as_safe_string`/`hash_name`, and `NamedEnumerate` for numbered
  keys. See <https://zeldamods.org/wiki/AAMP>.
- **BYML** (`.byml`/`.sbyml`, versions < 8 in BOTW): maps, sequences, scalars.
  `BymlHashValue` wraps 32-bit hash keys. See
  <https://zeldamods.org/wiki/BYML>.
- **Messages**: `Msg_<lang>.product.sarc` (a SARC of `.msbt` files inside
  `Pack/Bootup_<lang>.pack`), merged per label through `msyt`, keeping the base
  MSBT group count and header. The 14 BOTW languages are in `Language`
  (`uk-content/src/constants.rs`); `bootup_path()` and `message_path()` give the
  paths. See <https://zeldamods.org/wiki/Message_archives>.
- **Game data and ecosystem**: `GameData/gamedata.sarc` (`gamedata.ssarc`; BYML
  flag tables split into 4096-flag chunks), `GameData/savedataformat.ssarc`,
  `Ecosystem/AreaData.sbyml`, `Ecosystem/LevelSensor.sbyml`,
  `Ecosystem/StatusEffectList.sbyml`, `ShopGameDataInfo.sbyml`. See
  <https://zeldamods.org/wiki/Gamedata.ssarc>.
- **Actor, event, and quest data**: `Actor/ActorInfo.product.sbyml` (parallel
  `Actors`/`Hashes` arrays), resident actors and events, actor params in actor
  packs (`*.bgparamlist`, `*.baiprog`, `*.bas`, `*.baslist`, `*.bdrop`,
  `*.bmodellist`, `*.bphysics`, …), `Event/EventInfo.product.sbyml`,
  `QuestProduct.sbquestpack`, `Tips*.byml`, `BarslistInfo`, `CookData.sbyml`,
  `.bdemo` demos. See <https://zeldamods.org/wiki/ActorInfo.product.sbyml>.
- **Maps**: `*.mubin` map units (`MapUnit`; objects and rails keyed by
  `HashId`), `CDungeon/Static.smubin` (`Static`), `MainField/Static.smubin`
  (`MainStatic`), `Location`, `LazyTraverseList`, and supporting structs under
  `uk-content/src/map/mainfield/`.
- **Animation and model data**: `.bas` (`AnimSeq`, whole-file replacement with
  reference validation), `*.bmodellist` (`ModelList`), `*.baniminfo`, `.bumii`,
  actor link files (`ActorLink*.bxml`).
- **Unhandled binary data** (`.bfevfl` event flows, `.bmodelsh`, models, audio,
  textures, etc.): stored raw (`ResourceData::Binary`) and not merged, so the
  highest-priority copy wins. `BinaryOverride` holds bytes that failed a
  specific parser, with the error, and always wins. See
  <https://zeldamods.org/wiki/Content/Pack>.

### RSTB (Resource Size Table)

- File: `System/Resource/ResourceSizeTable.product.rsizetable`, usually
  Yaz0-compressed on disk as `...product.srsizetable`. Keys are canonical
  resource paths (`Aoc/0010/...` for DLC-loaded resources). The Wii U table is
  big-endian. Without a valid header, the game treats it as a flat CRC32 table;
  CRC lookup wins and the name table is the fallback. See
  <https://zeldamods.org/wiki/ResourceSizeTable.product.rsizetable> and
  <https://zeldamods.org/wiki/Help:Updating_the_RSTB>.
- Values estimate uncompressed resource-heap allocation, not file size. A
  resource that grows after decompression needs an entry at least as large as
  the estimate; missing or small values cause load failures, crashes, or
  load-screen hangs. `.bas`/`.baslist` entries must stay valid (ZeldaMods warns
  against deleting them). Packs, `ActorInfo.product.sbyml`, and files inside
  `gamedata.sarc` are not listed. Details:
  <https://zeldamods.org/wiki/Resource_system#Resource_size_calculation>.
- Estimates are computed in `uk-mod/src/unpack.rs` with `rstb::calc`
  (`estimate_from_slice_and_name`, `calc_from_size_and_name`). Excluded:
  extensions `pack, bgdata, txt, bgsvdata, yml, msbt, bat, ini, png, bfstm, py, sh`
  and the name `ActorInfo.product.byml` (`RSTB_EXCLUDE_EXTS`/`_NAMES`). The
  message pack key is `Message/Msg_<lang>.product.sarc`.
- `uk-manager/src/deploy.rs::apply_rstb` writes the merged
  `System/Resource/ResourceSizeTable.product.srsizetable` from the stock table.
  It only **raises** entries (`existing < new`), never lowers them, and removes
  entries reported as `None`. Check this path when reviewing a new merger or a
  serialization size change.

### Vanilla file map and `ResourceReader`

- `crates/uk-reader/data/filemap_wiiu.json` and `filemap_nx.json` map each
  canonical path to `[aoc, update, base]` relative file paths. The first
  non-empty slot wins; the Switch map has no update tier. A path containing `//`
  names a nested SARC member (`container//member` or
  `container//inner//member`).
- A path absent from the map is a mod-added resource, not a vanilla file.
  `ResourceReader::get_bytes_uncached` returns `ROMError::FileNotFound` for both
  a map miss and a missing mapped file, and callers depend on telling these
  apart: BNP inflation and merge treat `FileNotFound` as genuine absence only
  when `!dump.has_vanilla_entry(path)`. A mapped resource that is corrupt or
  unreadable must fail and name the file or pack. Never collapse `FileNotFound`
  into a generic error or fall back to a different vanilla copy.
- `ResourceReader::get_data` canonicalizes, caches (30s idle / 10k entries; SARC
  cache 100), Yaz0-decompresses, and parses with `ResourceData::from_binary`
  (`BinType::Nintendo`) or CBOR (`BinType::MiniCbor`, for mod entries). A new
  reader backend implements `ResourceLoader` (serde/typetag + `DynClone`) and
  adds a constructor.

## Resource merging model (uk-content)

- Core traits (`uk-content/src/lib.rs`):
  - `Mergeable { diff(&self, other) -> Self; merge(&self, diff) -> Self }`
  - `Resource { from_binary(data) -> Result<Self>; into_binary(self, Endian) ->
    Vec<u8>; path_matches(path) -> bool }`

  `base.merge(&base.diff(&other))` should reproduce `other`. Mod packages store
  diffs, which are applied in load order over the vanilla base.
- Dispatch (`uk-content/src/resource.rs`):
  - `ResourceData` is `Binary`, `Mergeable(MergeableResource)`, or
    `Sarc(SarcMap)`.
  - `MergeableResource::from_binary` tries an ordered chain of
    `T::path_matches(name)` checks, then generic `AAMP`/`BYML` (version < 8)
    fallbacks, then returns `None`. If a specific type matches but fails to
    parse, the result is `BinaryOverride((bytes, error))`, not a failure.
  - `ResourceData::from_binary` treats files under 0x10 bytes, `Dummy` names, and
    unmatched files as `Binary`. It detects mergeable SARCs by magic at offset 0
    or 0x11 and `is_mergeable_sarc`.
  - `MergeableResource::merge` panics only on mismatched variants. Binary data is
    replaced by the highest-priority version.
- Concrete mergers (49 in `MergeableResource`):
  - **Actor params** (`actor/params/`): `GeneralParamList` (`bgparamlist`),
    `AISchedule`, `AnimationInfo`, `AIProgram` (custom recursive), `ASList`
    (`baslist`, custom), `AnimSeq` (`.bas`, parser/validator in `as/`),
    `AttClient`, `AttClientList`, `Awareness`, `BoneControl`, `Chemical`,
    `DamageParam`, `DropTable` (`bdrop`, renumbers tables/columns),
    `LifeCondition`, `ActorLink` (custom delete sets), `Lod`, `ModelList` (deep
    custom), `Physics` (custom), `Recipe` (`brecipe`, **whole-file
    replacement**), `RagdollBlendWeight`, `RagdollConfig`, `RagdollConfigList`,
    `ShopData`, `UMii`. Simple AAMP types use `impl_simple_aamp!(T, 0)`.
  - **Actor, event, quest, meta**: `ActorInfo` (`ActorInfo.product.sbyml`, deep
    `SortedDeleteMap<u32, Byml>` diff), `ResidentActors`, `EventInfo`,
    `ResidentEvents`, `QuestProduct`, `Tips`, `BarslistInfo`.
  - **Map**: `MapUnit` (`.mubin` objects/rails, `SortedDeleteMap<u32, Byml>`),
    `Static` (`CDungeon/Static`), `MainStatic` (`MainField/Static`),
    `LazyTraverseList`, `Location`.
  - **Data and ecosystem**: `GameDataPack` (`gamedata.sarc`, 17 flag tables split
    into 4096-entry chunks), `SaveDataPack` (`savedataformat.ssarc`),
    `ShopGameDataInfo`, `CookData`, `AreaData`, `LevelSensor` (order-sensitive
    series), `StatusEffectList`, `ChemicalRes`, `Demo`.
  - **Messages, archives, config**: `MessagePack` (`Msg_*.product.sarc`),
    `FontArchive` (`.bfarc`), `LayoutArchive` (`.blarc`), `WorldInfo`
    (`normal.bwinfo`).
  - **Fallbacks**: `GenericAamp`, `GenericByml` (shallow map merge; BYML
    deletions are `Byml::Null`), `BinaryOverride`.
- Delete collections (`util/collections.rs`): `DeleteVec`, `DeleteSet`,
  `SortedDeleteSet`, `DeleteMap`, and `SortedDeleteMap` keep `(item, deleted)`
  tombstones. `diff` emits added and changed entries plus tombstones for
  removals; `merge` applies them; owned iteration and live accessors skip them.
  Use these wherever higher-priority mods must be able to delete entries.
  `deep_diff`/`deep_merge` handle nested mergeable maps.
- Special merge semantics to preserve:
  - `AnimSeq` (`.bas`) and `Recipe` (`.brecipe`) are whole-file,
    highest-priority-wins. Making them field-level merges would be a deliberate
    format change. `.bas` files must still keep valid RSTB entries.
  - `MessagePack` merges labels per MSBT file, keeps the base group count and
    header, and preserves mod-added labels.
  - `LevelSensor`, `StatusEffectList`, `ActorLink`, `DropTable`, `ModelList`,
    `Physics`, `AIProgram`, `ASList`, `MainStatic`, and `MapUnit` have custom
    semantics; check their tests before proposing changes.
  - `ActorInfo::into_binary` emits both `Actors` and the parallel `Hashes` array.
    `InfoSource` lets actor param types surface info entries.
- `uk-content-derive` provides `#[derive(BymlData)]` and `#[derive(ParamData)]`
  for simple structs whose field names match BYML keys or AAMP parameters (rename
  with `#[name = "..."]`). Prefer them to hand-written conversions.

### Checklist: new resource merger

1. A module under the right `uk-content/src/<area>/` with serde, `Mergeable`, and
   `Resource` (`from_binary`, `into_binary`, `path_matches`), plus round-trip
   tests using a fixture in `crates/uk-content/test/...`.
2. Exports in the area's `mod.rs` and in the `pub use` of `resource.rs`.
3. A `MergeableResource` variant with its `Display` arm, `impl_from_res!`, and
   both `diff` and `merge` match arms.
4. A matcher in `MergeableResource::from_binary` **before** the generic
   AAMP/BYML ones, whose extension matching does not steal another type.
5. Both endians handled where the format differs, and `Delete*`/sorted
   collections for diffable data.
6. RSTB considered: new files that can grow need an entry, though some types are
   excluded (`RSTB_EXCLUDE_EXTS`/`_NAMES`).
7. Changing the stored diff format or enum is a **breaking mod format change**
   (old mods may fail until reinstalled). Note it in `CHANGELOG.md` and observe
   or bump `Meta::api` (a major mismatch is a hard error; a 0.x minor mismatch
   logs a warning).
8. `cargo test -p uk-content` passes (fixtures load relative to the crate dir).

## Mod format and archive handling

- **UKMM mod ZIP** (`book/src/mod_format.md`, `crates/uk-mod`): an ordinary ZIP
  whose entries use compression method `Stored`.
  - `meta.yml` and `manifest.yml` are uncompressed YAML at the root.
  - Each resource sits at its canonical path as CBOR (`minicbor_ser` encoding of
    `ResourceData`/`MergeableResource`), compressed with zstd level 8 and the
    shared dictionary `crates/uk-mod/data/zsdic`. Keep that dictionary stable.
  - The decompressor tries the dictionary first, then plain zstd for old mods.
- `Meta` fields: `api` (defaults to the current `CARGO_PKG_VERSION`), `name`,
  `version`, `author`, `category` (aliases `""`→`None`, `"Meme/Gimmick"`→`Meme`,
  `"Skin/Texture"`→`Texture`), `description`, `platform` (`!Specific Wii U`,
  `!Specific Switch`, or `Universal`), `url`, `option_groups` (YAML field), and
  `masters: IndexMap<usize, (String, String)>`. The mod's identity hash covers
  `name`, `version`, `author`, `platform`, and `description`; this `Mod` hash is
  the profile key.
- `Manifest` (`manifest.yml`) has `content` and `aoc` sets of root game files
  (see [Canonical resource paths](#canonical-resource-paths)). `resources()`
  converts entries to canonical paths (`.s` removed, `Aoc/0010/` prefixed);
  `languages()` finds message and bootup language packs.
- Options: `options/<option path>/manifest.yml` plus resources under
  `options/<option path>/`. `OptionGroup` is tagged `type`, with variants
  `ExclusiveOptionGroup` (single choice plus `default`) and
  `MultipleOptionGroup` (multiple choice plus `defaults`). Each option has
  `name`, `description`, `path`, and `requires`. `OptionsPrompt::resolve`
  enforces required groups. A mod's `enabled_options` selects optional
  resources; `ModReader::get_versions` returns base, option, then `Aoc/0010/...`
  fallback.
- Thumbnails: the packer accepts a root `thumb`/`thumbnail`/`preview` in
  PNG/JPG/SVG. `image` in `info.json`/`rules.txt` is resolved separately
  (`meta_image_ref`/`image_file_name`) and stored as `thumb.*`. Remote image URLs
  are fetched by the `uk-manager` conversion paths (`convert_bnp`,
  `mods::convert_gfx`), not by `uk-app` packaging.
- `ModReader::open`/`open_peek` accept a ZIP or a directory with `meta.yml` and
  `manifest.yml`. `OpenError::{MissingMeta, NotAnArchive}` and
  `is_not_ukmm_mod()` let `uk-app::open` route other archives to legacy/BNP
  conversion. API check: a different major is an error; an older or newer 0.x
  minor is a warning.
- **Development / legacy layout** (same as BCML):
  - Wii U: `content/`, `aoc/`, `options/<option>/{content,aoc}`.
  - Switch: `01007EF00011E000/romfs/`, `01007EF00011F001/romfs/`,
    `options/<option>/01007EF00011E000/romfs/`.

  `ModPacker` (`uk-mod/src/pack.rs`) walks this layout and diffs resources
  against the dump masters. It skips stock-identical files (`botw_utils` stock
  hashes), sizetables, tiny files, and direct `Pack/Bootup_*`; adds an empty
  `Aoc/0010/Pack/AocMainField.pack` when needed; and rejects unmergeable binary
  assets in `Universal` mods.
- Metadata autofill:
  - `rules.txt` (Cemu/BCML `[Definition]` INI) is read by
    `ModPacker::parse_rules`: `name` and `description`, with platform inferred
    from the content/aoc folders, version `0.1.0`, and `url` unset.
  - `info.json` is read by `parse_info`: `name`, `desc`, `version`, `platform`
    (`wiiu`/`switch`), `options.multi`/`options.single`; `url` is unset and
    `image` is handled as a thumbnail.
  - With neither, `uk-app` returns `Inspection::NeedsMeta` and the frontend
    supplies a name and blank meta.
- Archive sniffing (`uk-app/src/sniff.rs`, `open.rs`): mod roots are `content`,
  `aoc`, `01007EF00011E000`, `01007EF00011F001`; BNP roots also include `logs`;
  7z archives need a BNP marker (`logs/` or `info.json`). `open_mod` tries BNP
  conversion first (`is_probably_a_bnp` → `uk_manager::bnp::convert_bnp`), then
  `ModReader::open_peek`, then legacy folder/archive packing with
  `uk_manager::mods::convert_gfx` (ZIP, 7z, RAR, loose folders; finds
  `rules.txt`/`info.json` inside).
- Persisted mod data: keep field names and serde aliases; give new
  `Meta`/`Manifest` fields a `default`; keep the plain-zstd decode fallback.
  Any change to the `ResourceData`/`MergeableResource` CBOR shape is breaking and
  needs a reinstall note in `CHANGELOG.md`.

## BNP conversion pipeline (uk-manager/src/bnp.rs)

The all-SARC inflation and strict corrupt-vanilla rules below describe the
current line; `bnp.rs` in `v0.17.3` predates them.

- Entry points: `unpack_bnp(core, path)` (a directory or 7z file; the legacy
  `.7z` extension is allowed) and `convert_bnp(core, path)` (unpack → parse
  `info.json`, else `rules.txt` → fetch image →
  `ModPacker::new(..., meta, [dump]).pack()`).
- If the root has `rules.txt` and **no** `info.json`, `old::Bnp2xConverter` first
  upgrades the BCML 2.x logs:
  - `logs/packs.log` CSV → `packs.json`
  - `logs/deepmerge.yml` → `deepmerge.aamp`
  - `logs/texts_<lang>.yml` / `newtexts_<lang>.sarc` → `texts.json`
  - wraps `gamedata.yml`/`savedata.yml` in `{add, del}`
  - adds `Objs`/`Rails` sections to `map.yml`
- `BnpConverter::convert_root` reads `logs/packs.json` (skipping 21-character
  `Pack/Bootup_*.pack` keys), adds **every SARC in content/aoc found by magic**
  (`find_sarcs`/`is_sarc_file`: `SARC` at offset 0 or 0x11) to the inflation set,
  and runs the handlers in this order: `actorinfo (logs/actorinfo.yml)`,
  `aslist (aslist.aamp)`, `areadata (areadata.yml)`,
  `deepmerge (deepmerge.aamp)`, `drops (drops.json)`, `dstatic (dstatic.yml)`,
  `events (eventinfo.yml)`, `gamedata (gamedata.yml)`,
  `mainstatic (mainstatic.yml)`, `maps (map.yml)`, `quests (quests.yml)`,
  `residents (residents.yml)`, `savedata (savedata.yml)`, `shops (shop.aamp)`,
  `effects (effects.yml)`, `texts (texts.json)`. It then reopens, inflates, and
  writes every tracked pack (skipping a zero-length `AocMainField.pack`).
- Handler targets (canonical resources):
  - ActorInfo: `Actor/ActorInfo.product.sbyml`
  - AreaData, EventInfo, GameData, SaveData, ResidentActors, StatusEffectList:
    inside `Pack/Bootup.pack`
  - messages: `Pack/Bootup_<lang>.pack//Message/Msg_<lang>.product.sarc`
  - quests: `Pack/TitleBG.pack//Quest/QuestProduct.sbquestpack`
  - map statics: `Pack/AocMainField.pack`, `Pack/TitleBG.pack`, and
    `Aoc/0010/Map/...`
  - drop tables and shop AAMP: actor packs
  - `.baslist` AAMP files, and nested `deepmerge.aamp` entries
    (`parse_aamp_diff("FileTable")` supports any `//` depth)

  `inject_into_sarc` writes compressed members through 2- or 3-part SARC paths.
- Options: the root is converted first, then `convert_root` runs for each
  `options/<name>/`, saving and resetting map state per option. Option master
  data prefers a file already copied into the BNP root over the dump.
  `parent_packs` lets option SARCs inherit the root's pack contents.
- Invariants (covered by tests in `bnp.rs`):
  - **Inflate every SARC in a BNP** from the base dump, not just `packs.json`
    entries. BCML could not delete SARC members, so omitted packs may be
    stripped; inflation restores base members and recursively fills nested SARCs
    (`.sarc/.pack/.bactorpack/.bmodelsh/.stats/.ssarc/...`).
  - A mapped but corrupt or unreadable vanilla resource is **fatal** and must
    name the resource and pack. Only a path outside the file map
    (`!has_vanilla_entry`) counts as absent: create an empty pack or leave it
    uninflated; mod-added drop tables skip `UNDERRIDE_CONST` items; absent
    deepmerge/aslist/shop targets keep a shipped file or warn.
  - `logs/drops.json` builds AAMP drop tables (`Header.TableNum/TableXX`,
    `ColumnNum`, `ItemNameNN`/`ItemProbabilityNN`). `UNDERRIDE_CONST` resolves
    the stock probability from the dump only when needed. Mod-added tables absent
    from vanilla skip the underride item (Second Wind compatibility).
  - `logs/gamedata.yml` (`{type: {add, del}}`) applies all flag tables, including
    stage revival flags split from `bool_data`/`s32_data`. Malformed flag values
    fail with the flag name.
  - `logs/texts.json` selects `game_lang.nearest(&langs)`, merges into the stock
    `Msg_<lang>` pack, and errors with the language and resource if absent.
  - If a mod's special SARC (`gamedata`, `savedataformat`, `tera_resource.*`,
    `Dungeon`, `Bootup_`, `AocMainField`) cannot parse, the base SARC is used.

### Checklist: new BNP log handler

1. A `bnp/<name>.rs` module, called from `convert_root` (order matters for shared
   resources such as maps and gamedata).
2. Stock data obtained through `BnpConverter::get_master_*`, never assuming
   absence without `has_vanilla_entry`.
3. Injection through `inject_into_sarc` or the pack writers, with options
   handled.
4. A focused fixture test in `bnp.rs` (see the
   `converter_with_log`/`dump_with_bootup_member` helpers and `uk-testkit`).

## Deployment, profiles, and state

- `Manager` (`uk-manager/src/core.rs`) is the facade. It owns the shared
  `Arc<RwLock<Settings>>`, the mod and deploy managers, and the preinstall
  lock/cache. `init_with_mode(mode)` overrides the platform for the session
  **without saving** (used by `ukmm --mode`). `reload()` re-reads settings and
  rebuilds both managers; `change_profile(name)` switches the mod manager profile
  and saves it to the platform config.
- `settings.yml` (format v2 via `FORMAT_VERSION`; a missing version reads as 1,
  and saves write 2):
  - Fields: `current_mode`, `system_7z`, `storage_dir`, `check_updates`
    (`None`/`Stable`/`Beta`), `show_changelog`, `last_version`, `wiiu_config`,
    `switch_config`, and legacy `lang` (read for migration, never serialized).
  - Each `PlatformSettings` has `language`, `profile`,
    `dump: Arc<ResourceReader>`, and `deploy_config: Option<DeployConfig>`.
  - `Platform` is `WiiU` (big-endian) or `Switch` (little-endian).
  - Format v2 and the per-frontend UI-state split are current-line only; v0.17.3
    keeps `lang` in `settings.yml` and uses one `ui.json`.
- Saving settings validates both platform drafts (`SettingsDraft::validate`)
  before building settings. Changing deploy layout, method, or output wipes the
  old output first, and a failed wipe aborts the save. Changing `storage_dir`
  logs a warning and does not move existing mods.
- Config directory (`Settings::config_dir()`), in priority order:
  `UKMM_CONFIG_DIR` (current line only), `<exe>/config` with `--portable`, then
  the dirs2 config dir `ukmm`. Default storage is
  `dirs2::data_local_dir()/ukmm` (`<exe>/data` when portable).
  `Settings::load_from(path)` puts default storage beside `path` when settings
  are missing or invalid.
- Storage layout:
  - `<storage>/{wiiu,nx}/mods/<sanitized name>.zip` (shared by profiles)
  - `<storage>/{wiiu,nx}/profiles/<Profile>/profile.yml` and `.../merged/` (merge
    output)
  - `<storage>/{wiiu,nx}/pending.yml` (pending deploy log)
  - `<storage>/{wiiu,nx}/cache/mods.yml` plus cached archives (preinstall cache)
  - `<storage>/projects`

  Frontend state is `<config>/ui-<frontend>.json` (`ui-gpui.json`,
  `ui-egui.json`; legacy `ui.json` is migrated on load). Zoom and UI language
  live there, not in `settings.yml`.
- Profiles: `profile.yml` serializes
  `Profile { mods: HashMap<usize, Mod>, load_order: Vec<usize> }`. A `Mod` stores
  `meta`, `enabled_options`, `enabled`, `path`, and its metadata hash.
  - `load_order` is the merge order. `ModUnpacker` folds enabled mods in `mods()`
    order, so later entries overwrite earlier ones (higher priority wins).
  - Validation repairs hashes and paths, drops missing mods, keeps only listed
    mods, and appends unlisted ones. An unreadable archive or malformed
    `profile.yml` is skipped or loaded empty with a warning, never overwritten.
  - `mods::Manager::mods()` returns only enabled mods in load order.
    `mods_by_manifest` selects mods affecting a manifest; manifest read errors
    are fatal and name the mod.
  - A same-name install replaces only with a greater `lenient_semver` version.
    Deleting a mod removes its archive only if no other profile references it.
    Adding it to another profile keeps its enabled state and options and shares
    the archive.
- Deploy config: `output`, `method` (`Copy`/`HardLink`/`Symlink`), `auto`,
  `cemu_rules`, `executable`, `layout` (`WithoutName`/`WithName`).
  `final_output_paths`:
  - Wii U: `<output>/{content,aoc/0010}` or
    `<output>/BreathOfTheWild_UKMM/{content,aoc/0010}`.
  - Switch: `<output>/01007EF00011E000/romfs` and
    `<output>/01007EF00011F001/romfs`, optionally with `BreathOfTheWild_UKMM`
    before `romfs`.
- Apply and deploy:
  - `apply(manifest)`: `None` remerges everything (clears the merged dir and
    merges all enabled mods). `Some(manifest)` merges only the affected mods and
    requested files, removing orphans from the merged dir.
  - `apply` then calls `apply_rstb`. After a full remerge with a deploy config,
    it rebuilds `pending.yml` from merged vs deployed output
    (`pending_from_merged`).
  - `deploy()` follows the pending log. Symlink mode links the content and aoc
    roots (Wii U links the `aoc` parent, so `aoc/0010` is the target) and fixes
    dangling links. Copy and hardlink modes process pending deletes, then copy or
    link files in parallel. Hard links require the same volume. Windows symlinks
    try a directory junction first, then a symlink.
  - For Wii U Cemu with `cemu_rules`, an embedded `rules.txt` is written if
    missing.
- Pending log (`deploy/pending_log.rs`): `content_copies`, `aoc_copies`,
  `content_deletes`, `aoc_deletes` as nested `Folder` maps. Old `{files, delete}`
  logs convert on load.
- Preinstall archive cache (`uk-manager/src/preinstall.rs`, current line /
  0.17.4+): copies installed file archives to `<platform>/cache/mods.yml` plus
  `<hash>-<filename>`, and `Reinstall` rebuilds from them. Folder installs and
  archives that predate the cache are not cached.
- `uk-manager::util` provides atomic copies (`<name>.ukmm-tmp` + rename), 7z
  extraction (system `7z` or `sevenz_rust`), a temp-folder registry, and remote
  meta-image fetch (15s timeout, 16 MiB cap).

## Application layer, CLI, and frontends

### Session

- `uk-app` is frontend-agnostic with no GUI dependency. `Session::open(core)`
  starts one worker thread that receives `(JobId, Command, background)` jobs over
  flume, broadcasts `Event`s to every subscriber, and updates an
  `Arc<RwLock<Arc<Snapshot>>>`.
- `dispatch`/`try_dispatch` run foreground jobs (emit `JobStarted`, set
  `Snapshot::busy`). `dispatch_background`/`try_dispatch_background` emit
  `BackgroundJobStarted` and never set `busy`. If the worker is stopped, the
  `try_` variants return `Err(AppError::WorkerUnavailable)` and the others report
  it through `Event::Error` and `JobDone(Err)`. Worker panics are caught as
  `AppError::Other`.
- After each job, the worker clears `busy`, increments `revision`, publishes the
  snapshot, emits `Revision` then `JobDone`, and clears the dump cache.
- `Snapshot::entries` holds all mods (enabled and disabled) in load order.
  `ModId(pub usize)` is the mod hash; frontends must command by `ModId`, never by
  row index.
- Commands (`session/command.rs`, serde) cover
  Open/OneClick/Install/InstallBatch,
  enabled/options/move/apply/deploy/remerge/pending/uninstall, profiles,
  update/reinstall/dev-update/extract, reload, Cemu/BCML import,
  package/parse-meta, updates, emulator/folder opening, URL registration, and
  save-settings. `State::handle` (`session/handlers.rs`) maps each to a private
  `State` method (`inspect_path`, `one_click`, `install`, `apply`, …).
- Handlers run only on the worker thread and **never block on user input**. They
  emit `Inspection::{Ready, NeedsOptions, NeedsMeta, WrongPlatform,
  MissingMasters}`, and the frontend answers `Ready`/`NeedsOptions`/`NeedsMeta`
  with a follow-up command. `classify` emits `MissingMasters` before
  `Ready`/`NeedsOptions`; it is advisory in the session (the GUI warns and can
  continue), but `uk-cli` treats it as an error during auto-install and `open`.
- Mutations save the profile immediately and accumulate in an in-memory,
  per-profile `dirty` manifest. `Apply` calls `uk_app::apply_changes` (saves mod
  states and order, runs `deploy::Manager::apply(dirty)`, auto-deploys if
  configured) and restores the staged manifest if the merge fails.
- Updates read the old and new manifests before replacing files. `SaveSettings`
  validates, wipes old output when required (aborting on failure), saves,
  reloads, cancels pending, and optionally resets the pending log.
- Common call paths:
  - `State::inspect_path` → `open::open_mod` (`sniff` → `ModReader::open_peek` /
    `convert_bnp` / `mods::convert_gfx`) → `State::classify` → `Inspection`
  - `State::one_click` → `host::oneclick::download_oneclick` → `inspect_path`
  - `State::apply` → `apply_changes` → `with_mod_manager` (`set_enabled`,
    `set_order`, `save`) → `with_deploy_manager` (`apply`, optional `deploy`)
  - `State::package` → `package::package_mod` → `ModPacker::pack`
- Frontends and session handlers should reuse these helpers rather than copying
  them: `view::{sort_entries, filter_entries, load_index_of}`,
  `order::{move_ids, move_selected}`, `options::required_satisfied`,
  `profile::{ProfileName, ProfileService}`, `sniff`, `setup`, `open::open_mod`,
  and `package::{package_mod, parse_meta, dev_update_mods, extract_mods}`.
  `uk_app::model` re-exports the core types frontends need.

### Checklist: new session command

1. The `Command` variant, with its name in `variant_name()` and `variant_names()`
   (exhaustive matches force this).
2. A handler branch in `session/handlers.rs`. If it needs input, an `Inspection`
   variant handled by each frontend.
3. An xflags subcommand in `uk-cli/src/lib.rs` (regenerated by the contributor
   with `env UPDATE_XFLAGS=1 cargo build`), plus the `COMMAND_COVERAGE` row and
   `SUBCOMMANDS` entry; `crates/uk-cli/tests/coverage.rs` fails if coverage is
   incomplete.
4. GPUI (`crates/uk-gpui/`) and legacy EGUI (`src/gui/`) wiring, plus `en.json`
   localization keys.
5. Tests under `uk-app`/`uk-cli` (serde round-trip is enforced for `Command`).

### CLI and frontends

- CLI (`uk-cli`, documented in `book/src/cli.md`):
  - Globals: `-d/--debug`, `-p/--portable`, `--mode <wiiu|switch>`
    (session-only), `-D/--deploy`, `-j/--json`.
  - Subcommands mirror the session; `SUBCOMMANDS` and `COMMAND_COVERAGE` in
    `crates/uk-cli/src/lib.rs` are authoritative (e.g. `list`, `open`,
    `one-click`, `install`, `install-batch`, `enable`, `disable`, `options`,
    uninstall/move/apply/deploy/remerge/pending commands, profiles,
    `update-from`, `reinstall`, `dev-update`, `extract`, `reload`, `import-cemu`,
    `migrate-bcml`, `package`, `parse-meta`, `check-updates`, `save-settings`,
    `mode`).
  - The 0.17 CLI is `src/cli.rs`, with only
    install/package/uninstall/remerge/deploy/mode.
  - Mod indices are **1-based** (`MoveTo.index` is 0-based internally).
  - `install` enables and applies. Mutating commands apply in the same invocation
    because the dirty manifest is in memory.
  - `--json` prints one `{"event":…}` object per event and a `{"snapshot":…}`
    line after each revision; progress goes to stderr.
  - Exit codes: 0 success, 1 command failed, 2 malformed invocation (never starts
    the GUI).
- Frontends: root `main.rs` requires a GUI feature; it runs `uk_gpui::main` with
  `gui-gpui`, otherwise EGUI `gui::main`. `ukmm-legacy`
  (`src/bin/ukmm-legacy.rs`) is EGUI-only.
  - State files come from `Settings::frontend_state_file(frontend)`:
    `ui-gpui.json` for GPUI, and `ui-egui.json` for EGUI (`theme`, `list_state`,
    `picker_state`, `tree`, `lang`, `zoom_factor`).
  - `uk-gpui` entry points: `startup.rs`/`app.rs` (window and event/IPC loop),
    `session.rs` (`Bridge`), `state.rs` (`UiState`), `mods.rs`,
    `settings.rs`/`settings_window.rs`, `setup.rs`, `install.rs`, `package*.rs`.
    Other panels, modals, theme, and localization code share that folder.
  - The legacy EGUI app is `src/gui/`, with tabs
    Info/Install/Deploy/Mods/Log/Settings/Package.

### Startup and IPC

- Startup (`src/startup.rs`) consumes `UKMM_IPC_REPLACEMENT`, installs the rustls
  provider, parses `--mode`, and tries the CLI first (`Ukmm::from_env`), exiting
  2 on malformed input to a known subcommand. It then classifies the initial
  argument with `host::args::classify_arg` (`bcml:` one-click URL or local mod
  path) and prepares single-instance IPC.
- IPC (`src/ipc.rs`) is UDP on `127.0.0.1:6666`, authenticated with a per-user
  capability in the config dir, with explicit acknowledgement. If another
  instance is running, messages are forwarded and the new process exits. `--mode`
  refuses to forward:
  `"UKMM is already running. Close it before launching with --mode."`
- `IpcMessage::{OpenMod, OneClick, Error}` in `uk-app/src/host/oneclick.rs` is
  the live payload used by `src/ipc.rs`, startup, and both frontends. The
  `start_listener`, `oneclick`, and `open_mod_arg` helpers there are unused
  legacy ssilide code.
- On the 0.17 line, startup lived in `src/main.rs`; one-click IPC used ssilide
  and lived in `src/gui/tasks.rs` and `src/gui/tasks/handlers.rs`.
- On Windows, `main.rs` sets `windows_subsystem = "windows"` and startup handles
  the `AttachConsole`/`MessageBoxW` shims. GUI panics are logged and shown with
  `MessageBoxW` on Windows, stderr elsewhere.

### GameBanana one-click

- BOTW mods on GameBanana (hub: <https://gamebanana.com/games/5866>) come as
  `.bnp`, `.zip`, `.7z`, or `.rar`; UKMM also accepts loose graphic-pack/RomFS
  folders. Sniff/open handles all of these. BNPs may use a `.7z` extension, and
  the BNP pipeline upgrades old ones with `rules.txt` and conversion logs.
- The 1-click spec (<https://gamebanana.com/wikis/1999>): an installer registers
  a custom URL scheme, downloads the archive, and extracts ZIP/RAR/7z. Links are
  `schema:[URL_TO_ARCHIVE]` or
  `schema:[URL_TO_ARCHIVE],[MOD_TYPE],[MOD_ID]`. GameBanana checks installer
  compatibility per game and otherwise hides the link; authors can opt out with
  `.disable_gb1click`.
- BOTW links use the `bcml:` scheme:
  `bcml:https://gamebanana.com/mmdl/<fileID>,Mod,<modID>`. Mod pages are
  `https://gamebanana.com/mods/<modID>`; direct files are
  `https://gamebanana.com/dl/<fileID>`.
- UKMM deliberately registers **`bcml:`** so existing one-click buttons work
  without a UKMM-specific integration (implemented in `host/handlers.rs`):
  - Windows: `HKCU\Software\Classes\bcml` with `URL Protocol` and command
    `<exe> "%1"` (the exe path is not quoted).
  - Linux: `~/.local/share/applications/ukmm.desktop` with
    `MimeType=x-scheme-handler/bcml;`, plus `xdg-mime default` and
    `update-desktop-database`.
- **Known bug:** `host/oneclick.rs::download_oneclick` truncates the URL at the
  first comma (`url.split(',').next()`), so `mod_name_for` receives empty
  `cat`/`id` and falls back to `oneclick_mod`. The intended lookup uses the
  `,Mod,<modID>` suffix:
  `https://api.gamebanana.com/Core/Item/Data?itemtype={cat}&itemid={id}&fields=name`.
  Flag it when reviewing this code.
- The download then requests the URL with redirects disabled
  (`http_redirect_location`; `mmdl` is a redirector that answers with
  `Location`), saves to a temp file named from the redirect path (fallback
  `<mod_name>.bnp`), and runs the normal inspect/install flow. Changes should use
  the `host/http.rs` helpers (User-Agent `UKMM`, timeouts) and keep the redirect
  behavior unless the `mmdl` response is verified.

## Testing

- `cargo test -p uk-content -p uk-reader -p uk-mod -p uk-manager -p uk-app` must
  pass with no setup. Tests generate fake dumps and mods with `uk-testkit`
  (`DumpBuilder`/`FakeDump`/`ModBuilder`/`mod_zip_named` in
  `uk-testkit/src/lib.rs`; synthetic Switch NCA/BKTR packages from
  `switch_packages()` in `switch.rs`). New tests must be self-contained,
  generating their own fixtures (zips, temp dirs) instead of relying on the
  developer's machine.
- Config isolation: use `Settings::load_from(tempdir)` with
  `Manager::init_with(settings)` (or `init_with_mode_from`), or set
  `UKMM_CONFIG_DIR` for binary-level tests. Never read or write the real config.
  `uk-testkit` is a dev-dependency only.
- Test locations: `uk-content` fixtures in `crates/uk-content/test/`;
  end-to-end session tests in `uk-app/src/session/tests.rs`; synthetic mod merges
  in `tests/e2e.rs`; manager/mod/deploy behavior in `tests/manager.rs`; the real
  binary with `--json`/`UKMM_CONFIG_DIR` in root `tests/cli.rs`.
- Optional tests:
  - `crates/uk-app/tests/real_dump.rs`: real-dump compatibility; run with
    `UKMM_TEST_DUMP` and `--ignored`.
  - Switch packages: set `UKMM_TEST_SWITCH_BASE`, `UKMM_TEST_SWITCH_UPDATE`, and
    `UKMM_TEST_SWITCH_KEYS`, then run
    `cargo test -p uk-reader reads_a_real_base_xci_and_update_nsp -- --ignored`.
- CI (`.github/workflows/rust.yml`, `pr.yml`):
  - nightly build of both frontends (`--all-features --all-targets`)
  - per-crate tests
  - `uk-gpui --lib -- --test-threads=1` everywhere, and
    `uk-gpui --all-targets -- --test-threads=1` on Ubuntu
  - root `cargo +nightly test --all-features --lib -- --test-threads=1` and
    `--test cli`
  - `-p uk-cli` (coverage test) and the layering greps
  - on PRs, `cargo +nightly clippy --all-features --all-targets -- -D warnings`

  `uk-gpui` tests share process/UI state, so always run them single-threaded.
  Linux CI installs GTK3, fontconfig, Wayland/X11/XKB, OpenSSL, zstd, ALSA, and
  Vulkan packages; Windows installs NASM.

## Key pitfalls

Check every proposal and review against these:

- Don't break persisted formats or the zstd dictionary.
- `FileNotFound` means absence only for paths outside the vanilla file map; a
  corrupt mapped resource is fatal.
- RSTB updates only go upward.
- GUI and dialog crates stay out of `uk-cli` and `uk-app` and below.
- Session handlers never block on UI. Never hold manager locks across I/O.
- User-facing changes need `book/` updates; breaking changes need a
  `CHANGELOG.md` entry with reinstall guidance.

## Further references

Beyond the links above:

- ZeldaMods: <https://zeldamods.org/wiki/Yaz0>,
  <https://zeldamods.org/wiki/Help:Creating_mods>,
  <https://zeldamods.org/wiki/Help:Using_mods>,
  <https://zeldamods.org/wiki/Help:Tools/UKMM>,
  <https://zeldamods.org/wiki/Help:Tools/BCML>.
- GameBanana: <https://gamebanana.com/mods/49832> (a BNP example),
  <https://gamebanana.com/tools/12110> (UKMM tool page on the Wii U hub).
- Project docs: `book/src/mod_format.md`, `book/src/load-order.md`,
  `book/src/setup/deploy.md`, `book/src/cli.md`, `book/src/migration.md`;
  BCML docs <https://github.com/NiceneNerd/BCML/tree/master/docs>;
  Torphedo BOTW-ModdingGuide <https://github.com/Torphedo/BOTW-ModdingGuide>.
