# AGENTS.md — U-King Mod Manager (UKMM)

UKMM is a mod manager and merger for *The Legend of Zelda: Breath of the Wild*
(Wii U and Switch), successor to BCML. Licensed **GPL-3.0-or-later**; source on
GitHub at `NiceneNerd/UKMM`. User documentation lives in `book/` (mdBook, published
to <https://nicenenerd.github.io/UKMM>) — update it when user-facing behavior
changes, and `CHANGELOG.md` on releases.

The stable 0.17 line is tagged `v0.17.3` / `v0.17.4`. That tree has the domain
crates and the legacy EGUI binary only (`src/cli.rs`, `src/gui/`). The working
tree adds the 0.20 application layer (`uk-app`, `uk-cli`, `uk-gpui`,
`uk-testkit`) plus Switch NSP/XCI reading, the preinstall archive cache,
`settings.yml` v2 with per-frontend `ui-*.json` state, `UKMM_CONFIG_DIR`, and
stricter BNP conversion. Sections naming `uk-app`, `uk-cli`, or `uk-testkit`
and statements marked "current line" describe the 0.20 tree; `uk-content`
formats/mergers and basic mod/deploy layouts apply to both. Before relying on a
BNP, RSTB, or settings detail on a 0.17.x branch, check that tag with
`git show v0.17.3:<path>`.

## Repository layout

Cargo workspace. Root package `ukmm` is the binary (edition 2024, `rust-version`
1.92 in `Cargo.toml` — authoritative over older MSRV notes; `uk-gpui` separately
declares Rust 1.100).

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
  uk-ui         Legacy EGUI helpers. Re-exports one egui/egui_dock/egui_extras version.
```

**Layering rule:** the dependency direction is
`uk-content → uk-mod / uk-reader → uk-manager → uk-app`, with `uk-util`,
`uk-localization`, and `uk-cli` as side crates. Only the root binary,
`uk-gpui`, and the legacy `uk-ui` may depend on a GUI toolkit or dialog library.
Keep it that way: no GUI toolkit or dialog library may appear in
`cargo tree -p uk-app` or any lower crate. CI enforces this by grepping
`cargo tree -p uk-app` for `egui|eframe|rfd|winit|gpui` and `uk-cli` for those
plus `uk-ui`.

### Where to change what

- New/changed resource merger or diff semantics → `uk-content` (`resource.rs`
  plus the type's module and tests).
- Mod ZIP fields, packing, unpacking, mod API checks → `uk-mod`.
- Dump/package reading, vanilla file lookup, endianness → `uk-reader` (dump
  configuration/UI belongs in `uk-app::settings` and `setup`).
- BNP logs and BCML 2.x conversion → `uk-manager/src/bnp.rs` and `bnp/*.rs`.
- Profiles, mod install/storage, deployment, pending log, settings →
  `uk-manager` (plus `uk-app::settings`/`apply`/`session` for validation and
  orchestration).
- A new user action → `uk-app::session::Command` + handler, then `uk-cli`
  and each frontend; see the command checklist in "Application layer, CLI, and
  frontends".
- Startup, CLI-vs-GUI dispatch, single-instance IPC → `src/startup.rs`,
  `src/ipc.rs`; `bcml:` URL registration and GameBanana one-click download →
  `uk-app/src/host/handlers.rs` and `host/oneclick.rs`.
- Settings validation, dump drafts, and output-wipe checks →
  `uk-app/src/settings.rs` (`SettingsDraft`, `PlatformDraft`, `DumpDraft`,
  `SettingsDraft::wipe_needed`); setup checks/probes → `uk-app/src/setup.rs`
  (`inspect_setup`, `probe_platforms`).

## Building

Requirements: Rust 1.92+, a C++17 compiler, and CMake 4+ (C dependencies such as
roead/rstb build via cmake). On Linux install `libgtk-3-dev` for EGUI and a
Vulkan loader/driver for GPUI; on Windows, NASM. GPUI needs Rust 1.100 or newer.
Then:

```sh
cargo build --release      # from repo root
```

CI builds with `cargo +nightly build` and runs `cargo +nightly test -p uk-content`;
PRs also get clippy via clippy-check. Releases are built with cargo-dist (see
`[workspace.metadata.dist]`), Windows MSI via WiX (`wix/`, `[package.metadata.wix]`).
Distribution builds enable both `gui-gpui` and `gui-egui`: `ukmm` uses GPUI when
`gui-gpui` is enabled, and `ukmm-legacy` is always EGUI. The default feature set
is `gui-egui`.

## Formatting — nightly rustfmt only

`rustfmt.toml` uses **unstable features**, so always format with nightly:

```sh
cargo +nightly fmt --all
```

Key rules from `rustfmt.toml` (max width 100 by default):

- `group_imports = "StdExternalCrate"` + `imports_granularity = "Crate"` +
  `reorder_imports`: one `use` per crate, grouped std / external / crate.
- `struct_field_align_threshold = 4`: align struct field names when a struct has
  enough fields (see existing structs, e.g. in `uk-manager`).
- `use_field_init_shorthand`, `use_try_shorthand`: use `Foo { x }` and `?`.
- `wrap_comments` + `comment_width = 100`, `format_code_in_doc_comments`,
  `format_strings`, `normalize_doc_attributes`.
- `force_multiline_blocks`, `overflow_delimited_expr`, `condense_wildcard_suffixes`,
  `reorder_impl_items`, `version = "Two"` (edition 2024 idioms).

Do not reformat files you didn't touch; keep diffs minimal.

## Lints and code conventions

- Library crates start with `#![deny(clippy::unwrap_used)]` (uk-content, uk-manager).
  **No `unwrap`/`expect`/`panic!` in library code** — use `anyhow`/`anyhow_ext`
  with `.context(...)`, or `thiserror` for typed errors (see `uk-content`). If a
  spot truly can't avoid it, scope an `#[allow]` to the item, don't remove the
  crate-level deny. The GUI (`src/`) is more relaxed, but prefer `Result` there too.
- Errors: `anyhow_ext::{Context, Result}` in most crates; attach context at every
  layer. Logging via `log` macros — the in-app log only shows targets starting
  with `uk`, so use them. GPUI bridges `log` into `tracing`; startup must not
  install `env_logger` before GPUI initializes logging.
- Locks: `parking_lot` (not std). Maps: `rustc_hash` `FxHashMap`, `dashmap` where
  concurrent. Strings: `smartstring` in hot paths. Filesystem: `fs_err as fs`.
  `uk_content::util` also provides Fx `HashMap`/`HashSet` and `IndexMap`/`IndexSet`
  aliases. Use deterministic ordered containers (`BTreeMap`, `IndexMap`,
  `SortedDelete*`) for anything serialized or compared; never `HashMap` output.
- Serde everywhere for persisted formats; keep existing on-disk formats
  (`settings.yml`, `profile.yml`, `pending.yml`, `meta.yml`, `ui.json`) compatible.
  New persisted fields must be optional or have `#[serde(default)]`; do not
  rename/remove existing fields.
- `Settings::config_dir()` is a process-global: `UKMM_CONFIG_DIR`, else
  `<exe>/config` with `--portable`, else the dirs2 config dir (`ukmm`). Tests
  must never touch the real config — use tempdirs and `Settings::load_from(path)`.
- Localization: add new UI strings to `crates/uk-localization/localization/en.json`
  and use `.localize()` (`LocString`); other languages fall back to English.
  Keys are grouped by PascalCase prefixes (`Settings_*`, `Mod_*`, `Deploy_*`).
  Each frontend calls `LOCALIZATION.write().update_language(&lang)` at startup
  and when the language changes.

## Domain primer: Breath of the Wild resources

UKMM turns mods into one valid game overlay. The game loads **resources** by
canonical path from SARCs and loose files; UKMM parses the editable ones into
mergeable structures, stores diffs in mod archives, and merges diffs over a
vanilla base. Background reading:
<https://zeldamods.org/wiki/Resource_system> and
<https://zeldamods.org/wiki/Help:Resolving_mod_conflicts>.

### Canonical resource paths

- `uk_content::canonicalize` defines UKMM's resource identity: `/` separators;
  strip leading `content/`, `Content/`, `romfs/`, `atmosphere/titles/`,
  `atmosphere/contents/`, and `01007EF00011E000/romfs/`; map Switch DLC paths
  (`01007EF00011F001/romfs/`, E001/E002/F002 variants) and `aoc/...` to the
  `Aoc/0010/` prefix; strip the Yaz0 marker `.s` from the extension
  (`foo.sbyml` → `foo.byml`). Example:
  `content\Actor\Pack\Enemy_Lizal_Senior.sbactorpack` →
  `Actor/Pack/Enemy_Lizal_Senior.bactorpack`.
- `manifest.yml` lists root game files relative to the content/aoc root, with
  no platform prefix: `Actor/ActorInfo.product.sbyml` and
  `Pack/Bootup_USen.pack` in `content`, and `Map/CDungeon/Static.smubin` /
  `Pack/AocMainField.pack` in `aoc`. Nested SARC members are not listed.
- `.s*` marks Yaz0-compressed files on disk; canonical names drop the `s`.
  `uk-content` never decompresses/compresses; callers (`uk-reader`, `uk-mod`,
  `uk-manager`) do. RSTB keys use the canonical (uncompressed) path.
- Resource type is selected by path/extension, not just format: e.g.
  `.bgparamlist` and `.blifecondition` are both AAMP; `ActorInfo.product.sbyml`,
  `CookData.sbyml`, `LevelSensor.sbyml`, `gamedata.sarc` and others are matched
  by file name. Specific matchers must come before the generic AAMP/BYML
  fallbacks (see "Resource merging model"). See
  <https://zeldamods.org/wiki/Canonical_resource_path>.

### Platforms and endianness

- Wii U = big endian; content root `content/`, DLC `aoc/0010/`.
- Switch = little endian; content root `01007EF00011E000/romfs/`, DLC
  `01007EF00011F001/romfs/`. Title IDs: base `01007EF00011E000`, update
  `01007EF00011E800`, DLC `01007EF00011F001`. Supported game versions are Wii U
  1.5.0 and Switch 1.6.0.
- AAMP files are identical on both platforms. BYML, SARC, MSBT, and RSTB are
  endian-specific; `Resource::into_binary(endian)` must handle both. A dump's
  endianness comes from the selected platform setting, not the folder name.
- Dumps: unpacked dirs (`content/` + `update/` + `aoc/` for Wii U; RomFS dirs
  for Switch) and Wii U WUA (`ZArchive`) on both lines; the current line adds
  plain Switch NSP/XCI with `prod.keys` (`uk-reader/src/packages.rs`; NSZ/XCZ/
  split XCI unsupported).
  Marker files validate dirs: Wii U base `Map/MainField/A-1/A-1.00_Clustering.sblwp`,
  update `Actor/Pack/Enemy_Lynel_Dark.sbactorpack`, DLC `Pack/AocMainField.pack`.
  See <https://zeldamods.org/wiki/Help:Dumping_games>.

### Formats UKMM knows

- **SARC family** (`.pack`, `.bactorpack`, `.sbactorpack`, `.ssarc`, `.sarc`,
  `.bfarc`, `.blarc`, `.bmodelsh`, `.stats`, `.stera`, `.genvb`, …): `SARC` magic
  (or Yaz0 header then `SARC` at offset 0x11). `.bfarc` and `.blarc` merge as
  file-level maps (`FontArchive`, `LayoutArchive`). Other SARCs are container
  maps (`ResourceData::Sarc(SarcMap)` tracks alignment and member names); their
  members are stored as separate canonical resources and nested SARCs are
  addressed `container//member` or `container//outer//member`. Some SARC-like
  files are intentionally not merged as maps (`EXCLUDE_EXTS` = `genvb`, `sarc`,
  `arc`; `tera_resource.*` names). See <https://zeldamods.org/wiki/SARC>.
- **AAMP** (`ParameterIO`/`ParameterList`/`ParameterObject`; actor params,
  `normal.bwinfo`, `system.bchmres`, …). AAMP keys are CRC32 hashes; use
  `ParameterExt::as_safe_string`/`hash_name` and `NamedEnumerate` for numbered
  keys. See <https://zeldamods.org/wiki/AAMP>.
- **BYML** (`.byml`/`.sbyml`, versions < 8 in BOTW): maps, sequences, scalars;
  `BymlHashValue` wraps 32-bit hash keys. See <https://zeldamods.org/wiki/BYML>.
- **Messages**: `Msg_<lang>.product.sarc` (SARC of `.msbt` files inside
  `Pack/Bootup_<lang>.pack`); merged per label via `msyt`, preserving the MSBT
  group count/header from base. Languages: `Language` in
  `uk-content/src/constants.rs` (14 BOTW languages); `bootup_path()` and
  `message_path()` give the paths. See
  <https://zeldamods.org/wiki/Message_archives>.
- **Game data / ecosystem**: `GameData/gamedata.sarc` (`gamedata.ssarc`,
  BYML flag tables split into 4096-flag chunks), `GameData/savedataformat.ssarc`,
  `Ecosystem/AreaData.sbyml`, `Ecosystem/LevelSensor.sbyml`,
  `Ecosystem/StatusEffectList.sbyml`, `ShopGameDataInfo.sbyml`.
  See <https://zeldamods.org/wiki/Gamedata.ssarc>.
- **Actor/event/quest data**: `Actor/ActorInfo.product.sbyml` (includes parallel
  `Actors`/`Hashes` arrays), resident actors/events, actor params in actor packs
  (`*.bgparamlist`, `*.baiprog`, `*.bas`, `*.baslist`, `*.bdrop`, `*.bmodellist`,
  `*.bphysics`, …), `Event/EventInfo.product.sbyml`, `QuestProduct.sbquestpack`,
  `Tips*.byml`, `BarslistInfo`, `CookData.sbyml`, `.bdemo` demos.
  See <https://zeldamods.org/wiki/ActorInfo.product.sbyml>.
- **Map files**: `*.mubin` map units (`MapUnit`; objects/rails keyed by `HashId`),
  `CDungeon/Static.smubin` (`Static`), `MainField/Static.smubin` (`MainStatic`),
  `Location`, `LazyTraverseList`, and supporting MainField structs under
  `uk-content/src/map/mainfield/`.
- **Animations/model data**: `.bas` (`AnimSeq`, whole-file replacement with
  reference validation), `*.bmodellist` (`ModelList`), `*.baniminfo`, `.bumii`,
  actor link files (`ActorLink*.bxml`).
- **Unhandled/binary data** (`.bfevfl` event flows, `.bmodelsh`, models, audio,
  textures, etc.): stored as raw bytes (`ResourceData::Binary`); those files are
  not merged, so the highest-priority copy wins. `BinaryOverride` stores bytes
  that failed a specific parser, together with the error, and always wins.
  See <https://zeldamods.org/wiki/Content/Pack>.

### RSTB (Resource Size Table)

- File: `System/Resource/ResourceSizeTable.product.rsizetable` (on disk usually
  Yaz0-compressed as `...product.srsizetable`). Keys are canonical resource
  paths (`Aoc/0010/...` for DLC-loaded resources). Wii U RSTB is big endian.
  Without a valid header the game treats it as a flat CRC32 table; CRC lookup
  wins, name table is fallback. See
  <https://zeldamods.org/wiki/ResourceSizeTable.product.rsizetable> and
  <https://zeldamods.org/wiki/Help:Updating_the_RSTB>.
- Values are estimated uncompressed resource-heap allocation sizes, not file
  sizes. An edited resource that grows after decompression needs an entry at
  least as large as the estimate; missing/small values cause load failures,
  crashes, or load-screen hangs. `.bas`/`.baslist` entries must stay valid
  (ZeldaMods warns against deleting those entries). Packs themselves,
  `ActorInfo.product.sbyml`, and files inside `gamedata.sarc` are not listed.
  The full explanation is at
  <https://zeldamods.org/wiki/Resource_system#Resource_size_calculation>.
- UKMM computes estimates in `uk-mod/src/unpack.rs` with `rstb::calc`
  (`estimate_from_slice_and_name`, `calc_from_size_and_name`). It excludes
  extensions `pack, bgdata, txt, bgsvdata, yml, msbt, bat, ini, png, bfstm, py, sh`
  and the name `ActorInfo.product.byml` (`RSTB_EXCLUDE_EXTS`/`_NAMES`).
  Message pack key is `Message/Msg_<lang>.product.sarc`.
- `uk-manager/src/deploy.rs::apply_rstb` writes the merged
  `System/Resource/ResourceSizeTable.product.srsizetable` from the stock table:
  it only **raises** an entry (`existing < new`), never lowers it, and removes
  entries reported as `None`. If you add a merger or change serialization size,
  check this path.

### Vanilla file map and `ResourceReader`

- `crates/uk-reader/data/filemap_wiiu.json` and `filemap_nx.json` map each
  canonical path to `[aoc, update, base]` relative file paths (first non-empty
  slot wins; the Switch/NX map has no update tier). A path containing `//`
  names a nested SARC (`container//member` or `container//inner//member`).
- A path absent from the map is not a vanilla file (a mod-added resource).
  `ResourceReader::get_bytes_uncached` returns `ROMError::FileNotFound` for
  both a map miss and a missing mapped file. Callers depend on this distinction:
  BNP inflation/merge treat `FileNotFound` as genuine absence only when
  `!dump.has_vanilla_entry(path)`; a mapped resource that is corrupt or
  unreadable must fail and name the file/pack. Never collapse `FileNotFound`
  into a generic error or fall back to a different vanilla copy.
- `ResourceReader::get_data` canonicalizes, caches (30s idle / 10k entries, SARC
  cache 100), Yaz0-decompresses, and parses via `ResourceData::from_binary`
  (`BinType::Nintendo`) or CBOR (`BinType::MiniCbor` for mod entries). Add new
  reader backends by implementing `ResourceLoader` (serde/typetag + `DynClone`)
  and adding a constructor.

## Resource merging model (uk-content)

- Core traits (`uk-content/src/lib.rs`): `Mergeable { diff(&self, other) ->
  Self; merge(&self, diff) -> Self }` and `Resource { from_binary(data) ->
  Result<Self>; into_binary(self, Endian) -> Vec<u8>; path_matches(path) ->
  bool }`. `base.merge(&base.diff(&other))` should reproduce `other`. Diffs are
  what mod packages store; merging applies them in mod load order over the
  vanilla base.
- Dispatch (`uk-content/src/resource.rs`): `ResourceData::{Binary,
  Mergeable(MergeableResource), Sarc(SarcMap)}`. `MergeableResource::from_binary`
  is an ordered chain of `T::path_matches(name)` checks, then generic
  `AAMP`/`BYML` (version < 8) fallbacks, then `None`. A parse error for a
  matched specific type becomes `BinaryOverride((bytes, error))` instead of
  failing. `ResourceData::from_binary` treats files under 0x10 bytes, `Dummy`
  names, and files with no match as `Binary`; it detects mergeable SARCs via magic at
  offset 0 or 0x11 and `is_mergeable_sarc`. `MergeableResource::merge` panics
  only on mismatched variants; binary data is replaced by the highest-priority
  version.
- Concrete mergers (49 in `MergeableResource`):
  - **Actor params** (`actor/params/`): `GeneralParamList` (`bgparamlist`),
    `AISchedule`, `AnimationInfo`, `AIProgram` (custom recursive),
    `ASList` (`baslist`, custom), `AnimSeq` (`.bas`, parser/validator in
    `as/`), `AttClient`, `AttClientList`, `Awareness`, `BoneControl`,
    `Chemical`, `DamageParam`, `DropTable` (`bdrop`, renumbers tables/columns),
    `LifeCondition`, `ActorLink` (custom delete sets), `Lod`, `ModelList`
    (deep custom), `Physics` (custom), `Recipe` (`brecipe`, **whole-file
    replacement**), `RagdollBlendWeight`, `RagdollConfig`, `RagdollConfigList`,
    `ShopData`, `UMii`. Simple AAMP types use `impl_simple_aamp!(T, 0)`.
  - **Actor/event/quest/meta**: `ActorInfo` (`ActorInfo.product.sbyml`, deep
    `SortedDeleteMap<u32, Byml>` diff), `ResidentActors`, `EventInfo`,
    `ResidentEvents`, `QuestProduct`, `Tips`, `BarslistInfo`.
  - **Map**: `MapUnit` (`.mubin` objects/rails `SortedDeleteMap<u32, Byml>`),
    `Static` (`CDungeon/Static`), `MainStatic` (`MainField/Static`),
    `LazyTraverseList`, `Location`.
  - **Data/ecosystem**: `GameDataPack` (`gamedata.sarc`, 17 flag tables split
    in 4096-entry chunks), `SaveDataPack` (`savedataformat.ssarc`),
    `ShopGameDataInfo`, `CookData`, `AreaData`, `LevelSensor` (order-sensitive
    series), `StatusEffectList`, `ChemicalRes`, `Demo`.
  - **Messages/archives/config**: `MessagePack` (`Msg_*.product.sarc`),
    `FontArchive` (`.bfarc`), `LayoutArchive` (`.blarc`), `WorldInfo`
    (`normal.bwinfo`).
  - **Fallbacks**: `GenericAamp`, `GenericByml` (shallow map merge; BYML
    deletions encoded as `Byml::Null`), `BinaryOverride`.
- Delete collections (`util/collections.rs`): `DeleteVec`, `DeleteSet`,
  `SortedDeleteSet`, `DeleteMap`, `SortedDeleteMap` keep `(item, deleted)`
  tombstones. `diff` emits added/changed entries plus tombstones for removals;
  `merge` applies tombstones. Owned iteration and live accessors skip tombstones.
  Use these for any collection where higher-priority mods must be able to
  delete entries. `deep_diff`/`deep_merge` handle nested mergeable maps.
- Special merge semantics to preserve:
  - Highest-priority-wins/whole-file replacement: `AnimSeq` (`.bas`) and
    `Recipe` (`.brecipe`). Do not turn these into field-level merges without a
    deliberate format change; `.bas` files must still keep valid RSTB entries.
  - `MessagePack` merges labels by MSBT file and keeps the base MSBT group
    count/header; labels added by mods are preserved.
  - `LevelSensor`, `StatusEffectList`, `ActorLink`, `DropTable`, `ModelList`,
    `Physics`, `AIProgram`, `ASList`, `MainStatic`, and `MapUnit` have custom
    semantics; check their tests before changing them.
  - `ActorInfo::into_binary` emits both `Actors` and the parallel `Hashes`
    array. `InfoSource` lets actor param types surface info entries.
- `uk-content-derive` provides `#[derive(BymlData)]` and `#[derive(ParamData)]`
  for simple structs whose field names match BYML keys/AAMP parameters (rename
  with `#[name = "..."]`); use them instead of hand-writing conversions.
- Adding a new resource merger:
  1. Add a module under the right `uk-content/src/<area>/`, with serde +
     `Mergeable` + `Resource` (`from_binary`, `into_binary`, `path_matches`) and
     round-trip tests using a fixture in `crates/uk-content/test/...`.
  2. Export it from the area's `mod.rs` and from `resource.rs`'s `pub use`.
  3. Add a `MergeableResource` variant, its `Display` arm, `impl_from_res!`,
     and both `diff`/`merge` match arms.
  4. Add the matcher in `MergeableResource::from_binary` **before** generic
     AAMP/BYML; make sure extension matching does not steal another type.
  5. Handle both endians where the format differs; use `Delete*`/sorted
     collections for diffable data.
  6. Consider RSTB: new files that can grow need an RSTB entry; some types are
     excluded (`RSTB_EXCLUDE_EXTS`/`_NAMES`).
  7. Changing the stored diff format or enum is a **breaking mod format
     change**: old mods may fail until reinstalled. Note it in `CHANGELOG.md`
     (and bump/observe `Meta::api`: major mismatch is a hard error, 0.x minor
     mismatch logs a warning).
  8. Run `cargo test -p uk-content` (fixtures load relative to the crate dir).

## Mod format and archive handling

- **UKMM mod ZIP** (`book/src/mod_format.md`, `crates/uk-mod`): ordinary ZIP,
  entries stored with compression method `Stored` (no ZIP-wide compression).
  `meta.yml` and `manifest.yml` are uncompressed YAML at the ZIP root; each
  resource is at its canonical path as CBOR (`minicbor_ser` encoding
  `ResourceData`/`MergeableResource`) compressed with zstd level 8 using the
  shared dictionary `crates/uk-mod/data/zsdic`. Keep that dictionary stable.
  The decompressor tries the dictionary first, then falls back to plain zstd
  for old mods.
- `Meta` fields: `api` (defaults to current `CARGO_PKG_VERSION`), `name`,
  `version`, `author`, `category` (aliases `""`→`None`, `"Meme/Gimmick"`→`Meme`,
  `"Skin/Texture"`→`Texture`), `description`, `platform` (`!Specific Wii U` /
  `!Specific Switch` / `Universal`), `url`, `option_groups` (YAML field), and
  `masters: IndexMap<usize, (String, String)>`. `meta.yml` is hashed into the
  mod's identity (`name`, `version`, `author`, `platform`, `description`); the
  `Mod` hash is the profile key.
- `Manifest` (`manifest.yml`) has `content` and `aoc` sets of root game files
  relative to the content/aoc root (for example `Actor/ActorInfo.product.sbyml`,
  `Pack/Bootup_USen.pack`; aoc `Map/CDungeon/Static.smubin`,
  `Pack/AocMainField.pack`), not nested SARC members. `resources()` converts
  entries to canonical paths with `.s` removed and `Aoc/0010/` prefixed;
  `languages()` finds message/bootup language packs.
- Options: `options/<option path>/manifest.yml` plus resources under
  `options/<option path>/`. `OptionGroup` is tagged `type`; variants are
  `ExclusiveOptionGroup` (single choice + `default`) and `MultipleOptionGroup`
  (multi choice + `defaults`); each option has `name`, `description`, `path`,
  `requires`. `OptionsPrompt::resolve` enforces required groups. A mod's
  `enabled_options` selects optional resources; `ModReader::get_versions`
  returns base, option, then `Aoc/0010/...` fallback.
- Thumbnails: the packer accepts root `thumb`/`thumbnail`/`preview` in
  PNG/JPG/SVG; `image` in `info.json`/`rules.txt` is resolved separately
  (`meta_image_ref`/`image_file_name`) and stored as `thumb.*`. Remote image
  URLs are fetched in the `uk-manager` conversion paths (`convert_bnp`,
  `mods::convert_gfx`), not by `uk-app` packaging.
- `ModReader::open`/`open_peek` accept a ZIP or a directory with `meta.yml` +
  `manifest.yml`. `OpenError::{MissingMeta, NotAnArchive}` and
  `is_not_ukmm_mod()` let `uk-app::open` route non-UKMM archives to legacy/BNP
  conversion. API check: different major → error; older 0.x minor → warning;
  newer minor → warning.
- **Development / legacy layout** (same as BCML): Wii U `content/`, `aoc/`,
  `options/<option>/{content,aoc}`; Switch `01007EF00011E000/romfs/`,
  `01007EF00011F001/romfs/`, `options/<option>/01007EF00011E000/romfs/`.
  `ModPacker` (`uk-mod/src/pack.rs`) walks this layout, diffs resources against
  the dump masters, skips stock-identical files (`botw_utils` stock hashes),
  sizetables, tiny files, and direct `Pack/Bootup_*`, adds an empty
  `Aoc/0010/Pack/AocMainField.pack` when needed, and rejects unmergeable binary
  assets in `Universal` mods.
- Metadata autofill: `rules.txt` is Cemu/BCML `[Definition]` INI read by
  `ModPacker::parse_rules` (`name`, `description`; platform inferred from
  content/aoc folders; version `0.1.0`, `url` unset). `info.json` is read by
  `parse_info` (`name`, `desc`, `version`, `platform` `wiiu`/`switch`,
  `options.multi`/`options.single`; `url` unset; `image` is handled separately
  for thumbnails). Without metadata, `uk-app` returns `Inspection::NeedsMeta`
  and the frontend supplies a name/blank meta.
- Archive sniffing (`uk-app/src/sniff.rs` and `open.rs`): mod roots are
  `content`, `aoc`, `01007EF00011E000`, `01007EF00011F001`; BNP roots also
  include `logs`; 7z archives need a BNP marker (`logs/` or `info.json`).
  `open_mod` tries BNP conversion first (`is_probably_a_bnp` →
  `uk_manager::bnp::convert_bnp`), then `ModReader::open_peek`, then legacy
  folder/archive packing via `uk_manager::mods::convert_gfx` (supports ZIP,
  7z, RAR, loose folders; `rules.txt`/`info.json` located inside).
- Compatibility rules for persisted mod data: keep existing field names and
  serde aliases; add new `Meta`/`Manifest` fields with `default`; never change
  `ResourceData`/`MergeableResource` CBOR shape without calling out a breaking
  format change and reinstall requirement in `CHANGELOG.md`; keep plain-zstd
  decode fallback.

## BNP conversion pipeline (uk-manager/src/bnp.rs)

- Entry points: `unpack_bnp(core, path)` (directory or 7z file; legacy `.7z`
  extension allowed) and `convert_bnp(core, path)` (unpack → parse `info.json`
  else `rules.txt` → fetch image → `ModPacker::new(..., meta, [dump]).pack()`).
- If the extracted root has `rules.txt` and **no** `info.json`, run
  `old::Bnp2xConverter` first: upgrades BCML 2.x `logs/packs.log` CSV →
  `packs.json`, `logs/deepmerge.yml` → `deepmerge.aamp`, `logs/texts_<lang>.yml`
  / `newtexts_<lang>.sarc` → `texts.json`, wraps `gamedata.yml`/`savedata.yml`
  in `{add, del}`, adds `Objs`/`Rails` sections to `map.yml`.
- `BnpConverter::convert_root` order: read `logs/packs.json` (skip 21-char
  `Pack/Bootup_*.pack` keys), then add **every SARC in content/aoc found by
  magic** (`find_sarcs`/`is_sarc_file`: `SARC` at offset 0 or 0x11) to the
  inflation set, then run handlers in this order:
  `actorinfo (logs/actorinfo.yml)`, `aslist (aslist.aamp)`, `areadata
  (areadata.yml)`, `deepmerge (deepmerge.aamp)`, `drops (drops.json)`,
  `dstatic (dstatic.yml)`, `events (eventinfo.yml)`, `gamedata (gamedata.yml)`,
  `mainstatic (mainstatic.yml)`, `maps (map.yml)`, `quests (quests.yml)`,
  `residents (residents.yml)`, `savedata (savedata.yml)`, `shops (shop.aamp)`,
  `effects (effects.yml)`, `texts (texts.json)`. Finally reopen/inflate/write
  every tracked pack (skipping a zero-length `AocMainField.pack`).
- Handler targets (canonical resources): ActorInfo
  (`Actor/ActorInfo.product.sbyml`); AreaData, EventInfo, GameData, SaveData,
  ResidentActors, and StatusEffectList inside `Pack/Bootup.pack`; messages in
  `Pack/Bootup_<lang>.pack//Message/Msg_<lang>.product.sarc`,
  quests in `Pack/TitleBG.pack//Quest/QuestProduct.sbquestpack`, map statics in
  `Pack/AocMainField.pack`/`Pack/TitleBG.pack` and `Aoc/0010/Map/...`,
  drop tables/shop AAMP files in actor packs, `.baslist` AAMP files, nested
  `deepmerge.aamp` entries (`parse_aamp_diff("FileTable")` supports arbitrary
  `//` depth). `inject_into_sarc` writes compressed members through
  2- or 3-part SARC paths.
- Options: the root is converted first, then each `options/<name>/` directory
  runs `convert_root` with map state saved/reset per option. Option master data
  prefers a file already copied into the BNP root over the dump. `parent_packs`
  lets option SARCs inherit the root's pack contents.
- Note: the all-SARC inflation and strict corrupt-vanilla rules below describe
  the current line; `v0.17.3`'s `crates/uk-manager/src/bnp.rs` predates them.
- Invariants (covered by tests in `bnp.rs`):
  - **Inflate every SARC in a BNP** from the base dump, not just `packs.json`
    entries. BCML could not delete SARC members, so omitted packs may be
    stripped; inflation restores base members and recursively fills nested
    SARCs (`.sarc/.pack/.bactorpack/.bmodelsh/.stats/.ssarc/...` extensions).
  - A vanilla resource that is mapped but corrupt/unreadable is **fatal** and
    must name the resource and pack. Only a path outside the vanilla file map
    (`!has_vanilla_entry`) counts as genuinely absent: create an empty pack or
    leave it uninflated; mod-added drop tables skip `UNDERRIDE_CONST` items;
    absent deepmerge/aslist/shop targets keep a shipped file or warn.
  - `logs/drops.json` builds AAMP drop tables (`Header.TableNum/TableXX`,
    `ColumnNum`, `ItemNameNN`/`ItemProbabilityNN`); `UNDERRIDE_CONST` resolves
    the stock probability from the dump only when needed. Mod-added tables absent
    from vanilla skip the underride item (Second Wind compatibility).
  - `logs/gamedata.yml` (`{type: {add, del}}`) applies all flag tables,
    including stage revival flags split from `bool_data`/`s32_data`; malformed
    flag values fail with the flag name.
  - `logs/texts.json` selects `game_lang.nearest(&langs)`, merges into the stock
    `Msg_<lang>` pack, and errors naming the language/resource if absent.
  - A corrupt special SARC (`gamedata`, `savedataformat`, `tera_resource.*`,
    `Dungeon`, `Bootup_`, `AocMainField`) falls back to the base SARC when the
    mod's pack cannot parse.
- Adding a BNP log handler: add a `bnp/<name>.rs` module, call it in
  `convert_root` (order matters for shared resources like maps/gamedata),
  obtain stock data via `BnpConverter::get_master_*` (never assume absence
  without `has_vanilla_entry`), inject with `inject_into_sarc`/pack writers,
  handle options, and add a focused fixture test in `bnp.rs` (see the
  `converter_with_log`/`dump_with_bootup_member` helpers and `uk-testkit`).
## Deployment, profiles, and state

- `Manager` (`uk-manager/src/core.rs`) is the facade: it owns shared
  `Arc<RwLock<Settings>>`, mod manager, deploy manager, and the preinstall
  lock/cache. `init_with_mode(mode)` overrides the current platform for the
  session **without saving** it (used by `ukmm --mode`). `reload()` re-reads
  settings and rebuilds both managers; `change_profile(name)` switches the mod
  manager profile and saves it into the platform config.
- `settings.yml` (format v2 via `FORMAT_VERSION`; missing version reads as 1,
  saves write 2): `current_mode`, `system_7z`, `storage_dir`, `check_updates`
  (`None`/`Stable`/`Beta`), `show_changelog`, `last_version`, `wiiu_config`,
  `switch_config`, legacy `lang` (read for migration, never serialized).
  Each `PlatformSettings` has `language`, `profile`, `dump: Arc<ResourceReader>`,
  and `deploy_config: Option<DeployConfig>`. `Platform` is `WiiU` (big) or
  `Switch` (little). Format v2 and the per-frontend UI-state split are
  current-line; v0.17.3 stores `lang` in `settings.yml` and uses one `ui.json`.
- Config dir: `UKMM_CONFIG_DIR` > `--portable` (`<exe>/config`) > dirs2 config
  dir `ukmm` (`Settings::config_dir()`); `UKMM_CONFIG_DIR` is current-line only.
  Default storage is
  `dirs2::data_local_dir()/ukmm` (or `<exe>/data` in portable mode);
  `Settings::load_from(path)` puts the default storage beside `path` when
  settings are missing or invalid.
- Storage layout: `<storage>/{wiiu,nx}/mods/<sanitized name>.zip` (shared by
  profiles), `<storage>/{wiiu,nx}/profiles/<Profile>/profile.yml` and
  `.../merged/` (merge output), `<storage>/{wiiu,nx}/pending.yml` (pending
  deploy log), `<storage>/{wiiu,nx}/cache/mods.yml` + cached archives
  (preinstall cache), `<storage>/projects`. Frontend state is
  `<config>/ui-<frontend>.json` (`ui-gpui.json`, `ui-egui.json`; legacy
  `ui.json` migrated on load); zoom/UI language live there, not in
  `settings.yml`.
- `profile.yml` serializes `Profile { mods: HashMap<usize, Mod>, load_order:
  Vec<usize> }`. A `Mod` stores `meta`, `enabled_options`, `enabled`, `path`,
  and its metadata hash. `load_order` is the merge order; `ModUnpacker` folds
  enabled mods in `mods()` order, so each later entry overwrites earlier ones
  (higher priority wins). Profile validation repairs hashes/paths, drops
  missing mods, keeps only listed mods, and appends unlisted mods; an unreadable
  archive or malformed `profile.yml` is skipped/loaded empty with a warning and
  is not overwritten. `mods::Manager::mods()` returns only enabled mods in load
  order; `mods_by_manifest` selects mods affecting a manifest (manifest read
  errors are fatal and name the mod). Same-name install replaces only with a
  greater `lenient_semver` version; deleting a mod removes its archive only
  when no other profile references it; adding to another profile preserves
  enabled state and options and shares the archive.
- Deploy config: `output`, `method` (`Copy`/`HardLink`/`Symlink`), `auto`,
  `cemu_rules`, `executable`, `layout` (`WithoutName`/`WithName`).
  `final_output_paths`:
  - Wii U: `<output>/{content,aoc/0010}` or
    `<output>/BreathOfTheWild_UKMM/{content,aoc/0010}`.
  - Switch: `<output>/01007EF00011E000/romfs` + `.../01007EF00011F001/romfs`
    or with `BreathOfTheWild_UKMM` inserted before `romfs`.
- `apply(manifest)`: `None` = full remerge (clear merged dir, merge all enabled
  mods); `Some(manifest)` = limited merge of affected mods, removing orphan
  files from the merged dir and merging only requested files. It then calls
  `apply_rstb`, and after a full remerge with a deploy config rebuilds
  `pending.yml` from merged vs deploy output (`pending_from_merged`).
  `deploy()` uses the pending log: symlink mode links content/aoc roots (Wii U
  links the `aoc` parent so `aoc/0010` is the target; fixes dangling links);
  copy/hardlink modes delete pending deletes then copy/hardlink files in
  parallel. Hard links require the same volume; Windows symlinks try a
  directory junction first, then symlink.
  For Wii U Cemu with `cemu_rules`, an embedded `rules.txt` is written if
  missing.
- Pending log (`deploy/pending_log.rs`): `content_copies`, `aoc_copies`,
  `content_deletes`, `aoc_deletes` as nested `Folder` maps; old `{files,
  delete}` logs convert on load. Saving settings validates both platform drafts
  (`SettingsDraft::validate`) before building settings; changing deploy
  layout/method/output wipes the old output before saving and a failed wipe
  aborts the save. Changing `storage_dir` does not move existing mods; it logs
  a warning.
- Preinstall archive cache (`uk-manager/src/preinstall.rs`, current line /
  0.17.4+): copies installed file archives to `<platform>/cache/mods.yml` +
  `<hash>-<filename>`; `Reinstall` rebuilds from it; folder installs and
  pre-cache archives are not cached.
- `uk-manager::util` has atomic copies (`<name>.ukmm-tmp` + rename), 7z
  extraction (system `7z` or `sevenz_rust`), temp-folder registry, and remote
  meta-image fetch (15s timeout, 16 MiB cap).

## Application layer, CLI, and frontends

- `uk-app` is frontend-agnostic and has no GUI dependency. `Session::open(core)`
  starts one worker thread that receives `(JobId, Command, background)` jobs
  over flume, broadcasts `Event`s to every subscriber, and updates an
  `Arc<RwLock<Arc<Snapshot>>>`. `dispatch`/`try_dispatch` run foreground jobs
  (emit `JobStarted`, set `Snapshot::busy`); `dispatch_background`/
  `try_dispatch_background` emit `BackgroundJobStarted` and never set `busy`.
  The worker catches panics as `AppError::Other`. `try_dispatch` and
  `try_dispatch_background` return `Err(AppError::WorkerUnavailable)` when the
  worker is stopped; `dispatch` and `dispatch_background` report the same
  failure through `Event::Error` and `JobDone(Err)`. After each job it clears
  `busy`, increments `revision`, publishes the snapshot, emits `Revision` then
  `JobDone`, and clears the dump cache. `Snapshot::entries` holds all mods
  (enabled and disabled) in load order; `ModId(pub usize)` is the mod hash —
  frontends must use `ModId`, never row indices, for commands.
- Commands (`session/command.rs`, serde) cover Open/OneClick/Install/
  InstallBatch, enabled/options/move/apply/deploy/remerge/pending/uninstall,
  profiles, update/reinstall/dev-update/extract, reload, Cemu/BCML import,
  package/parse-meta, updates, emulator/folder opening, URL registration, and
  save-settings. `State::handle` (`session/handlers.rs`) maps each command to a
  private `State` method (`inspect_path`, `one_click`, `install`, `apply`, ...).
  Handlers run only on the worker thread and **never block on user input**:
  they emit `Inspection::{Ready, NeedsOptions, NeedsMeta, WrongPlatform,
  MissingMasters}`. The frontend replies to `Ready`/`NeedsOptions`/`NeedsMeta`
  with a follow-up command (`OptionsPrompt::resolve` enforces required option
  groups). `classify` emits `MissingMasters` before `Ready`/`NeedsOptions`; it
  is advisory in the session (the GUI warns and the install can continue) but
  `uk-cli` treats it as an error during auto-install and `open`. Mutations save
  the profile immediately; changes accumulate in an in-memory per-profile
  `dirty` manifest; `Apply` calls `uk_app::apply_changes` (saves mod
  states/order, runs `deploy::Manager::apply(dirty)`, auto-deploys if
  configured) and restores the staged manifest if the merge fails. Updates read
  the old and new manifests before replacing files. `SaveSettings` validates,
  wipes old output when required (aborting on failure), saves, reloads, cancels
  pending, and optionally resets the pending log.
- Common call paths to start from: `State::inspect_path` → `open::open_mod`
  (`sniff` → `ModReader::open_peek` / `convert_bnp` / `mods::convert_gfx`) →
  `State::classify` → `Inspection`; `State::one_click` →
  `host::oneclick::download_oneclick` → `inspect_path`; `State::apply` →
  `apply_changes` → `with_mod_manager` (`set_enabled`, `set_order`, `save`) →
  `with_deploy_manager` (`apply`, optional `deploy`); `State::package` →
  `package::package_mod` → `ModPacker::pack`.
- Frontend-free helpers in `uk-app`: `view::{sort_entries, filter_entries,
  load_index_of}`, `order::{move_ids, move_selected}`,
  `options::required_satisfied`, `profile::{ProfileName, ProfileService}`,
  `sniff`, `setup`, `open::open_mod`, and `package::{package_mod, parse_meta,
  dev_update_mods, extract_mods}`. Frontends and session handlers should call
  these instead of adding new copies; `uk_app::model` re-exports the core types
  frontends need.
- Adding a session command end-to-end:
  1. Add the `Command` variant and its name to `variant_name()` and
     `variant_names()` (exhaustive matches force this).
  2. Add the handler branch in `session/handlers.rs`; add an `Inspection`
     variant if it needs input and handle it in each frontend.
  3. Add the xflags subcommand in `uk-cli/src/lib.rs` (regenerate xflags with
     `env UPDATE_XFLAGS=1 cargo build`) and add/update the
     `COMMAND_COVERAGE` row and `SUBCOMMANDS` entry;
     `crates/uk-cli/tests/coverage.rs` fails if coverage is incomplete.
  4. Wire GPUI (`crates/uk-gpui/`) and legacy EGUI (`src/gui/`) UI and add
     `en.json` localization keys.
  5. Add tests under `uk-app`/`uk-cli` (serde round-trip is enforced for
     `Command`).
- CLI (`uk-cli`, documented in `book/src/cli.md`): globals `-d/--debug`,
  `-p/--portable`, `--mode <wiiu|switch>` (session-only override), `-D/--deploy`,
  `-j/--json`. Subcommands mirror the session surface; the authoritative names
  are `SUBCOMMANDS` and `COMMAND_COVERAGE` in `crates/uk-cli/src/lib.rs` (for
  example `list`, `open`, `one-click`, `install`, `install-batch`, `enable`,
  `disable`, `options`, uninstall/move/apply/deploy/remerge/pending commands,
  profiles, `update-from`, `reinstall`, `dev-update`, `extract`, `reload`,
  `import-cemu`, `migrate-bcml`, `package`, `parse-meta`, `check-updates`,
  `save-settings`, `mode`). On the 0.17 line the CLI is `src/cli.rs` with only
  install/package/uninstall/remerge/deploy/mode. Mod indices are
  **1-based**; `MoveTo.index` is 0-based internally. `install` enables and
  applies; mutating commands apply in the same invocation because the dirty
  manifest is in-memory. `--json` prints one `{"event":…}` JSON object per
  event and a `{"snapshot":…}` line after each revision; progress goes to
  stderr. Exit codes: 0 success, 1 command failed, 2 malformed invocation
  (never starts the GUI).
- Frontends: root `main.rs` requires at least one GUI feature; with `gui-gpui`
  it runs `uk_gpui::main`, otherwise EGUI `gui::main`. `ukmm-legacy`
  (`src/bin/ukmm-legacy.rs`) is EGUI-only. GPUI state lives in `ui-gpui.json`;
  EGUI state in `ui-egui.json` (`theme`, `list_state`, `picker_state`, `tree`,
  `lang`, `zoom_factor`), both via `Settings::frontend_state_file(frontend)`.
  `uk-gpui` entry points: `startup.rs`/`app.rs` (window and event/IPC loop),
  `session.rs` (`Bridge`), `state.rs` (`UiState`), `mods.rs`, `settings.rs`/
  `settings_window.rs`, `setup.rs`, `install.rs`, `package*.rs`; other panels,
  modals, theme, and localization code live in the same folder. The legacy EGUI
  app is `src/gui/` with tabs Info/Install/Deploy/Mods/Log/Settings/Package.
- Startup and IPC (`src/startup.rs`, `src/ipc.rs`): startup consumes
  `UKMM_IPC_REPLACEMENT`, installs the rustls provider, parses `--mode`, tries
  the CLI first (`Ukmm::from_env`), exits 2 on malformed known-subcommand input,
  then classifies the initial argument with `host::args::classify_arg` (`bcml:`
  one-click URL or local mod path) and prepares single-instance IPC on UDP
  `127.0.0.1:6666` (authenticated with a per-user capability in the config dir;
  explicit acknowledgement). If another instance is running, messages are
  forwarded and the new process exits; `--mode` refuses to forward (`"UKMM is
  already running. Close it before launching with --mode."`). GUI panics are
  logged/shown via `MessageBoxW` on Windows, stderr elsewhere.
  `IpcMessage::{OpenMod, OneClick, Error}` in `host/oneclick.rs` is the live IPC
  payload used by `src/ipc.rs`, startup, and both frontends. On the 0.17 line
  this lived in `src/main.rs`.

### GameBanana one-click and references

- GameBanana BOTW mods are distributed as `.bnp`, `.zip`, `.7z`, or `.rar`;
  UKMM also accepts loose folders in the graphic-pack/RomFS layout. The BOTW hub
  is <https://gamebanana.com/games/5866>. Opening local files handles all of
  these through sniff/open; BNPs may carry a `.7z` extension and old BNPs with
  `rules.txt` plus conversion logs are upgraded by the BNP pipeline.
- GameBanana 1-click spec (<https://gamebanana.com/wikis/1999>): an installer
  registers a custom URL scheme, downloads the archive, and extracts ZIP/RAR/7z.
  Link form is `schema:[URL_TO_ARCHIVE]` or
  `schema:[URL_TO_ARCHIVE],[MOD_TYPE],[MOD_ID]`. GameBanana checks installer
  compatibility per game and hides the link otherwise; authors can opt out with
  `.disable_gb1click`. BOTW links use the `bcml:` scheme:
  `bcml:https://gamebanana.com/mmdl/<fileID>,Mod,<modID>`. Mod pages are
  `https://gamebanana.com/mods/<modID>` and direct files
  `https://gamebanana.com/dl/<fileID>`.
- UKMM deliberately registers the **`bcml:`** scheme (Windows: `HKCU\Software\
  Classes\bcml` with `URL Protocol` and command `<exe> "%1"` — the exe path is
  not quoted; Linux: `~/.local/share/applications/ukmm.desktop` with
  `MimeType=x-scheme-handler/bcml;` plus `xdg-mime default` and
  `update-desktop-database`), so existing GameBanana one-click buttons work
  without a UKMM-specific integration. `host/handlers.rs` implements
  registration; `host/oneclick.rs::download_oneclick` truncates the URL at the
  first comma (`url.split(',').next()`), so the current `mod_name_for` receives
  empty `cat`/`id` values and falls back to the sanitized name `oneclick_mod`;
  the intended lookup is
  `https://api.gamebanana.com/Core/Item/Data?itemtype={cat}&itemid={id}&fields=name`
  from the `,Mod,<modID>` suffix (a bug worth fixing if you touch this code).
  It then requests the URL with redirects disabled (`http_redirect_location`;
  `mmdl` is a redirector and answers with `Location`), downloads to a temp file
  named from the redirect path (fallback `<mod_name>.bnp`), and runs the normal
  inspect/install flow. Use `host/http.rs` helpers (User-Agent `UKMM`, timeouts)
  and keep the redirect behavior intact unless you verify the `mmdl` response.

## Testing

- `cargo test -p uk-content -p uk-reader -p uk-mod -p uk-manager -p uk-app` must
  pass with no setup. The tests generate fake dumps and mods through
  `uk-testkit` (`DumpBuilder`/`FakeDump`/`ModBuilder`/`mod_zip_named` in
  `uk-testkit/src/lib.rs`; synthetic Switch NCA/BKTR packages via
  `switch_packages()` in `switch.rs`). Anything new you add should be
  self-contained: generate fixtures (zips, temp dirs) in the test, don't depend
  on the developer's machine.
- Config isolation: construct settings with `Settings::load_from(tempdir)` and
  `Manager::init_with(settings)` (or `init_with_mode_from`), or set
  `UKMM_CONFIG_DIR` for binary-level tests. Never read/write the real config.
  `uk-content` fixtures live in `crates/uk-content/test/` (loaded relative to
  the crate dir); `uk-testkit` is a dev-dependency only.
- `uk-app/src/session/tests.rs` exercises the session end-to-end with temp
  sessions; `tests/e2e.rs` merges real synthetic mods through `uk-testkit`;
  `tests/manager.rs` covers manager/mod/deploy behavior; root `tests/cli.rs`
  runs the real binary with `--json`/`UKMM_CONFIG_DIR`.
- `crates/uk-app/tests/real_dump.rs` is the optional real-dump compatibility
  test; run it with `UKMM_TEST_DUMP` and `--ignored`. The optional Switch package
  test uses `UKMM_TEST_SWITCH_BASE`, `UKMM_TEST_SWITCH_UPDATE`, and
  `UKMM_TEST_SWITCH_KEYS`:
  `cargo test -p uk-reader reads_a_real_base_xci_and_update_nsp -- --ignored`.
- CI (`.github/workflows/rust.yml`, `pr.yml`): nightly build, both frontends
  (`--all-features --all-targets`), per-crate tests,
  `uk-gpui --lib -- --test-threads=1` everywhere and
  `uk-gpui --all-targets -- --test-threads=1` on Ubuntu, root
  `cargo +nightly test --all-features --lib -- --test-threads=1`, `--test cli`,
  `-p uk-cli` (coverage test), layering greps, and PR
  `cargo +nightly clippy --all-features --all-targets -- -D warnings`.
  `uk-gpui` tests share process/UI state, so always run them single-threaded.
  Linux CI installs GTK3, fontconfig, Wayland/X11/XKB, OpenSSL, zstd, ALSA, and
  Vulkan packages; Windows installs NASM.

## Key pitfalls

- Do not break persisted formats (`meta.yml`, `manifest.yml`, `settings.yml`,
  `profile.yml`, `pending.yml`, `ui-*.json`) or the zstd dictionary; add serde
  defaults for new fields and keep legacy migration paths.
- A path missing from the vanilla file map is mod-added; use
  `has_vanilla_entry` to distinguish it, and only then treat
  `FileNotFound` as genuine absence. A corrupt mapped vanilla resource is
  always fatal.
- RSTB updates are upward-only; `.bas`/`.baslist` entries must remain valid.
- Keep GUI/dialog crates out of `uk-app` and below, and out of `uk-cli`.
- Session handlers must not block on UI; inspect and return data, then let the
  frontend send the follow-up command. Never hold manager locks across I/O.
- UI language/zoom belong in per-frontend state (`ui-gpui.json`/`ui-egui.json`),
  not `settings.yml`; add strings only to `en.json`.
- User-facing changes need `book/` updates; mod-format/breaking changes need a
  `CHANGELOG.md` entry with reinstall guidance. Format with
  `cargo +nightly fmt --all` and keep unrelated formatting out of the diff.

## References

- ZeldaMods wiki: <https://zeldamods.org/wiki/Resource_system> (see
  `#Resource_size_calculation`),
  <https://zeldamods.org/wiki/ResourceSizeTable.product.rsizetable>,
  <https://zeldamods.org/wiki/Help:Updating_the_RSTB>,
  <https://zeldamods.org/wiki/Canonical_resource_path>,
  <https://zeldamods.org/wiki/SARC>, <https://zeldamods.org/wiki/Yaz0>,
  <https://zeldamods.org/wiki/AAMP>, <https://zeldamods.org/wiki/BYML>,
  <https://zeldamods.org/wiki/Message_archives>,
  <https://zeldamods.org/wiki/Gamedata.ssarc>,
  <https://zeldamods.org/wiki/ActorInfo.product.sbyml>,
  <https://zeldamods.org/wiki/Content/Pack>,
  <https://zeldamods.org/wiki/Help:Resolving_mod_conflicts>,
  <https://zeldamods.org/wiki/Help:Creating_mods>,
  <https://zeldamods.org/wiki/Help:Using_mods>,
  <https://zeldamods.org/wiki/Help:Tools/UKMM>,
  <https://zeldamods.org/wiki/Help:Tools/BCML>.
- GameBanana: <https://gamebanana.com/games/5866> (BOTW hub),
  <https://gamebanana.com/wikis/1999> (1-click spec),
  <https://gamebanana.com/mods/49832> (a BNP example),
  <https://gamebanana.com/tools/12110> (UKMM tool page on the Wii U hub).
- Project docs: `book/src/mod_format.md`, `book/src/load-order.md`,
  `book/src/setup/deploy.md`, `book/src/cli.md`, `book/src/migration.md`;
  BCML docs <https://github.com/NiceneNerd/BCML/tree/master/docs>;
  Torphedo BOTW-ModdingGuide <https://github.com/Torphedo/BOTW-ModdingGuide>.

## Platform notes

- `main.rs` sets `mimalloc` as global allocator and, on Windows,
  `windows_subsystem = "windows"`; startup handles `AttachConsole`/`MessageBoxW`
  shims.
- Windows builds embed `assets/ukmm.ico` via winres (build.rs).
- `src/ipc.rs` is the current single-instance transport (authenticated UDP on
  `127.0.0.1:6666`) using `IpcMessage` from `uk-app/src/host/oneclick.rs`;
  `uk-app/src/host/handlers.rs` registers the `bcml:` URL scheme. The
  `start_listener`, `oneclick`, and `open_mod_arg` helpers in `host/oneclick.rs`
  are unused legacy ssilide code. On the 0.17 line the one-click IPC used
  ssilide and lived in `src/gui/tasks.rs` and `src/gui/tasks/handlers.rs`.
