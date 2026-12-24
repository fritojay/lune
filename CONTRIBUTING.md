# Contributing

Lune is a fast, read-only, cross-platform desktop music player in Rust. Targets: macOS, Linux (Fedora), and Windows (x64).

Read `DEVELOPMENT.md` (setup, build, run) before making changes. The rules below apply to every change.

## Non-negotiables

- Never write, rename, move, or delete music files. Open them read-only. Never call lofty write APIs. The app writes only its own SQLite DB, cache, config, and log; a playlist the user exports, to the `.m3u8` or `.m3u` file they chose; and on Linux, the PulseAudio cookie when there is none, as libpulse would (`crates/pulse-cookie`).
- Audio callback: no allocation, locks, I/O, or logging. It only drains a lock-free ring buffer.
- Startup loads from SQLite. Scanning runs in the background. Lists are virtualized. Art is decoded off the UI thread.
- Gapless playback is required, and on by default. Preferences can turn it off: each track then plays out before the next one opens, as in players without gapless playback.
- No gpui types or gpui crate dependencies outside `crates/app`. `crates/ui` holds everything the UI does that needs no toolkit, and `crates/app` only draws it and forwards input to it. No business logic in `crates/app`.

## Layout

Cargo workspace (packages are named `lune-core`, `lune-engine`, `lune-pulse-cookie`, `lune-test`, `lune-ui`, `lune-app`, because a package named `core` would shadow Rust's built-in `core`):
- `crates/core`: scanner, lofty tags (read-only), SQLite, grouping, search, queue model
- `crates/engine`: Symphonia, rubato, cpal, ring buffer, gapless, gain stage
- `crates/pulse-cookie`: creates the PulseAudio cookie on Linux when there is none, for cpal's PulseAudio client
- `crates/test`: test data: the synthetic library (`synthetic`) the UI crates' tests and the track pane's benchmark load
- `crates/ui`: what the UI shows and does, with no UI toolkit, in layers:
  - `lune.rs`: `Lune`, the app without its window. It owns the parts and the state they share, and is the only place that connects them.
  - `state/`: the parts, as plain Rust: `Collection` (the library, its folders and the playlists), `Browser` (what the filter and main panes show), `Player` (playback and the queue) and `Preferences`, and what single views show, such as the album list and grid.
  - `services/`: under `state/`: the library thread, the settings file, saving, errors, and helpers. Other threads call a UI object only through `ui_thread::UiThread`, which `crates/app` implements for gpui.
  - `platform/`: media keys, Show in Folder, and the Flatpak's document portal paths, which need no toolkit.
  - `config.rs` reads the command line and the environment once; `logging.rs` sets up the log.
- `crates/app`: the window, on gpui-ce, over `crates/ui`. Each view (`window.rs`, `filter_pane.rs`, `track_list.rs`, `queue_pane.rs`, `player_bar.rs`, the dialogs) is a gpui entity with a `LuneEntity` (`lune.rs`), through which it reads and calls `Lune` and hears what changed; `ui_thread.rs` makes an entity a `UiThread`. `menus.rs` builds the menu bar (native on macOS, drawn by `menu_bar.rs` elsewhere), `theme.rs` has the colors and sizes, and `single_instance.rs` keeps one app per library. `main.rs` starts the app.

### Where state goes

- State has one owner, which gets what it needs when it is created. No global that a part must set before another can use it.
- Parts never change each other. When a change to one matters to another (deleted tracks leave the queue), `Lune` has a method that does both. A part that only reads another takes it as an argument.
- A part adds a `Change` for what it changed. Views redraw only on the changes they show: a `Position` change comes several times a second, and only the player bar follows it.

## Stack

symphonia (no system FFmpeg), cpal, rubato, rtrb, lofty, rusqlite (`bundled`, FTS5), notify, directories, souvlaki, tracing, thiserror, clap (derive, the app's arguments), gpui-ce (pinned exact versions), interprocess.

## Portability

- Use `PathBuf`/`OsString`. No string-built paths. No `std::os::unix` in `core` or `engine`.
- Get DB, cache, and config paths from `lune_core` (`default_db_path` and friends, in `paths.rs`), which uses `directories` except in a portable Windows install (a `data` folder beside the exe).
- Platform code (media keys, Now Playing) sits behind a trait.
- Do not unwrap path-to-string conversions.

## Build

- Exact setup steps live in `DEVELOPMENT.md`.
- `justfile` targets: `build`, `test`, `run`, `lint`, `fmt`.
- `cargo fmt` and `cargo clippy -- -D warnings` must pass.
- The toolchain is pinned in `rust-toolchain.toml`. `rust-version` in `Cargo.toml` (the MSRV) is checked by CI.
- Cargo skips crate versions published in the last 7 days when resolving dependencies (`.cargo/config.toml`), so a bad release has time to be caught first. For an urgent fix, take a newer one on purpose with `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo update -p <crate> --precise <version>`.
- Dependencies are checked by `cargo deny check` (advisories, yanked versions, licenses, sources; `deny.toml`) and `cargo vet` (`supply-chain/`), on every change and daily. Reviews published by Mozilla, Google, Bytecode Alliance, Embark, ISRG, and Zcash are imported (`supply-chain/config.toml`) and locked in `supply-chain/imports.lock`, which CI uses as is. When a dependency is added or updated, run `cargo vet`, which also fetches their newest reviews: review the diff it names and record it with `cargo vet certify`, or, if you can't review it, exempt it with `cargo vet add-exemption <crate> <version>`.

## Tests

- Tests are part of every feature. Derive them from the behavior being built.
- Cover edge cases, not just the happy path: empty and single-item inputs, boundaries, missing or malformed tags, unusual sample rates and formats, non-UTF-8 paths, and interactions such as editing the queue mid-playback.
- Test observable behavior through public APIs rather than implementation details, so tests survive refactors.
- Prefer properties over examples: state a rule that holds for every input and let `proptest` generate the inputs. Common shapes are round trips (save then load), invariants (a sort is a permutation ordered by its key, widths fill the row), model tests (random edit sequences on `Queue` compared with plain lists), hostile input (any bytes never panic), and clamps.
- Before adding a `#[test]`, look for a property, model, or table that already states the rule, and extend it: a variant in its generator, a line in its oracle (e.g. `sort_key` in `tests/browse/catalog_test.rs`), or a row in its table. Build generators from `ALL` arrays so new variants are covered without new tests. Shared generators (`arb_tracks`, `arb_grouping`, …) live in `test_util`.
- Keep example tests for what a generator can't express well: file-system and platform cases (links, non-UTF-8 paths), migrations, and slow end-to-end flows.
- Every bug fix comes with a test that fails without the fix. A pinned case in an existing table or a committed `proptest-regressions/` seed counts.
- `just test` runs everything. Run one crate's tests with `cargo test -p lune-core` or `cargo test -p lune-engine`, and one test with `cargo test -p lune-engine a_queue_edit`.
- Unit tests live in `src/tests/<module>_test.rs`, not inline. The source file ends with `#[cfg(test)] #[path = "tests/<module>_test.rs"] mod tests;`, and the test file starts with `use super::*;`. `test_util.rs` lives in `src/tests/` too. If modules nest later, `src/tests/` mirrors the nesting. Because `tests` is still a child module, it can reach private items. Integration tests that use only the public API go in the crate's `tests/` directory.
- Tests generate their own fixtures. Use `test_util` in each crate: temp dirs, generated WAV files, and fake tags injected through `scan_using`. Don't commit media files, and don't depend on ffmpeg in tests.
- Engine timing tests drive the output buffer handler and renderer on one thread (`Sim` in `tests/decode/mod_test.rs`) instead of relying on timing. Whole-player tests use the capture sink in fast mode (`test_util::play_to_end`), which writes exactly the frames played. `crates/ui` tests its queue on a real player too (`tests/state/player/queue_test.rs`), with the capture sink from the engine's `test-util` feature.
- `unwrap`/`expect` are fine in tests (`clippy.toml`). Test helpers that create or remove files need `#[expect(clippy::disallowed_methods, reason = "...")]`.

## Conventions

- No `unwrap()`/`expect()` in non-test code except true invariants; the `expect` message states the invariant, so no comment is needed.
- `thiserror` in libraries, `anyhow` in binaries only.
- Logging via `tracing`, never from the audio callback.
- Use inclusive language in code, comments, docs, and UI text.
- Avoid extra comments. Only comment when a reader would likely change the code wrongly without one (a workaround, a safety or realtime constraint, code that looks like a mistake but isn't), and say why in a line or two. Don't write comments or doc comments that restate what the code or its name already says.
- The settings and window-state files must load files written by newer versions: an unknown key or a value this version can't read never makes the file unreadable, and an unreadable value falls back to its default. Settings keep unknown keys so saving writes them back. The exception is `library_folders`: an unreadable list is an error, so the app never saves over the user's folders. A file without the list (empty after a crash, or edited by hand) leaves the library as it is instead of pruning it to no folders.

## Adding a browsable field

A field the filter pane can group by. Its definition goes in `crates/core/src/browse/field.rs` and its grouping in `browse/grouping.rs`; `browse/catalog.rs`, which builds the panes from those definitions, doesn't change:

1. Add the variant to `Field`, `Field::ALL`, and `field_count` in `tests/browse/field_test.rs`, and give it an entry in `Field::def`: where its key comes from, its label, and its placeholder when the tag is missing. A text field only needs `key`, `label`, and `missing` on top of `FieldDef::TEXT`.
2. Add a `Grouping` variant that lists it (to `Grouping::ALL`, `Grouping::def`, and `grouping_count` in `tests/browse/grouping_test.rs`), and its title in `Tab::title` in `crates/ui/src/state/sources.rs`. The grouping bar lists every tab of `Tab::all_tabs` (through `sources::sources`), so it gets one without other changes.
3. If the data isn't on `ListTrack` yet: add it to `ListTrack` and `LIST_TRACK_COLUMNS` in `query.rs`, write a migration in `db.rs`, read it in `tags.rs`, and bump `READER_VERSION`.

The proptests in `tests/browse/catalog_test.rs` run over `Grouping::ALL`, so the new grouping is tested without new tests.
