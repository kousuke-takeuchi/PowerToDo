# Duet MCP 1: core crate (`powertodo-core`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move the Tauri-free Rust code (`error`, `domain`, `store`, and the platform-free part of `sync`) into a new crate `powertodo-core`, so a later server binary (`powertodo-mcp`, plan 2) can use it without Tauri or GUI libraries. The app keeps every path (`crate::store::...`, `crate::sync::...`) and behaves exactly as before.

**Architecture:** `src-tauri/Cargo.toml` becomes a Cargo workspace root with one more member, `src-tauri/core` (package `powertodo-core`, lib `powertodo_core`). Files move with `git mv`, so history follows. The app re-exports the moved modules (`pub use powertodo_core::{domain, error, store};`). It keeps a small `sync` module that re-exports `powertodo_core::sync::*` and still declares the platform parts that need Tauri-adjacent build steps or OS keychains: `gdrive`, `oauth`, `secrets`, `tailnet`, `tailnet_inproc`. The only cross-boundary type, `tailnet::ResolveError` (used by `webdav::resolve_nas_url`), moves to core as `sync::resolve::ResolveError` and is re-exported from `tailnet`. No build script moves: the Google OAuth embedding, the target triple and the iOS tsnet linking stay in the app's `build.rs`, because the code that reads them stays in the app.

**Tech Stack:** Rust (edition 2024), Cargo workspaces, Tauri 2 (app only).

**Spec:** `docs/superpowers/specs/2026-12-03-duet-mcp-design.md` (approved 2026-12-03), section 1 and 「分け方」 row 1.

## Global Constraints

- No behaviour change in the desktop or iOS app. Every existing test keeps passing, unchanged except for `use` paths and visibility.
- `powertodo-core` must not depend on `tauri`, any `tauri-*` crate, `keyring`, `keyring-core`, `apple-native-keyring-store`, `objc2` or `objc2-foundation` (checked by `scripts/check-core-deps.sh`, Task 3).
- `git mv` for every moved file (history must follow). No code is rewritten beyond `use` paths, `pub(crate)` → `pub` where the app needs an item, and the `ResolveError` move.
- The app's `build.rs` is unchanged. `google-oauth.json`, `google-oauth-ios.plist` and `Signing.xcconfig` stay where they are, and no secret enters the repository.
- Dependencies: no new crates; the core crate takes the same versions the app already uses (copy the lines from `src-tauri/Cargo.toml`).
- Identifiers, comments and commit messages are English Conventional Commits. No `Co-Authored-By` or any other AI trailer in commits.
- Docs that describe the Rust layout and the test commands are updated in the same commit as the change (`CLAUDE.md`, `docs/internal/architecture.md`).

## Review Focus

1. A test-only helper (`#[cfg(test)]`) in a moved module that app tests (`commands`, `scheduler`, `calendar`) call will no longer exist when the app's tests compile. Each such helper must be moved behind a `test-support` feature of `powertodo-core` that the app enables as a dev-dependency feature, never deleted or duplicated. Checked by `cargo test --workspace` in Task 2.
2. `cargo test` in `src-tauri` without `--workspace` would silently stop running the moved tests. CI and the documented commands must run `--workspace`. Task 3.
3. iOS: `cargo check --target aarch64-apple-ios --lib` (CI) and the real device build (`scripts/ios-build.sh device`) must still pass; the iOS-only dependencies stay in the app. Task 3.
4. Glob re-export `pub use powertodo_core::sync::*;` next to local `pub mod gdrive;` etc. must not hide a name: a core item named like an app submodule would clash. Checked by compiling; listed in the report of Task 2.
5. `cargo clippy --workspace --all-targets -- -D warnings` must not gain new warnings from the move (it has 4 known errors in `store/project_store.rs` and `sync/engine.rs` from a newer toolchain before this plan; those may stay, but the same 4 must be the only ones). Task 3.

---

## File Structure

| File | Responsibility |
|---|---|
| `src-tauri/Cargo.toml` | `[workspace]` with member `core`; app depends on `powertodo-core` (path) and enables its `test-support` feature in dev-dependencies |
| `src-tauri/core/Cargo.toml` (new) | package `powertodo-core`, lib `powertodo_core`, the dependencies the moved code uses, feature `test-support` |
| `src-tauri/core/src/lib.rs` (new) | `pub mod domain; pub mod error; pub mod store; pub mod sync;` |
| `src-tauri/core/src/error.rs` | moved from `src-tauri/src/error.rs` |
| `src-tauri/core/src/domain/` | moved from `src-tauri/src/domain/` |
| `src-tauri/core/src/store/` | moved from `src-tauri/src/store/` |
| `src-tauri/core/src/sync/{mod,backend,base,engine,merge,state,tls,webdav}.rs` | moved from `src-tauri/src/sync/` |
| `src-tauri/core/src/sync/resolve.rs` (new) | `ResolveError` (moved out of `tailnet.rs`) |
| `src-tauri/src/lib.rs` | `pub use powertodo_core::{domain, error, store};` instead of `pub mod` for those |
| `src-tauri/src/sync/mod.rs` (new, small) | `pub use powertodo_core::sync::*;` plus `pub mod gdrive; pub mod oauth; pub mod secrets; pub mod tailnet; pub mod tailnet_inproc;` |
| `src-tauri/src/sync/tailnet.rs` | `pub use crate::sync::resolve::ResolveError;` instead of the enum |
| `scripts/check-core-deps.sh` (new) | fails if the core crate's dependency tree has a forbidden crate |
| `.github/workflows/ci.yml` | `--workspace` for test (and clippy if present), the core-deps check |
| `CLAUDE.md`, `docs/internal/architecture.md` | the new crate and the `--workspace` commands |

---

### Task 1: Workspace, core crate, `error` and `domain`

**Files:**
- Modify: `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`
- Create: `src-tauri/core/Cargo.toml`, `src-tauri/core/src/lib.rs`
- Move: `src-tauri/src/error.rs` → `src-tauri/core/src/error.rs`, `src-tauri/src/domain/` → `src-tauri/core/src/domain/`

**Interfaces:**
- Produces: crate `powertodo_core` with `pub mod domain; pub mod error;`. The app sees them as `crate::domain` and `crate::error` through `pub use`.

- [ ] **Step 1: Baseline.** In `src-tauri`, create the sidecar placeholder if missing (`touch binaries/powertodo-tailnet-$(rustc -vV | sed -n 's/host: //p')`, not committed), then run `cargo test` and write down the number of passing tests (`test result: ok. N passed`). Run `cargo clippy --all-targets -- -D warnings 2>&1 | grep -c '^error'` and write down that count and the 4 known error locations.

- [ ] **Step 2: Workspace and empty core crate.**

`src-tauri/Cargo.toml`: add at the top level (after `[package]` … sections, anywhere at top level):

```toml
[workspace]
members = [".", "core"]
resolver = "3"
```

Add to `[dependencies]`:

```toml
powertodo-core = { path = "core" }
```

`src-tauri/core/Cargo.toml`:

```toml
[package]
name = "powertodo-core"
version = "0.1.0"
edition = "2024"
description = "PowerToDo's Tauri-free core: model, xlsx store and sync"
publish = false

[lib]
name = "powertodo_core"

[features]
# Test helpers that the app's own tests use (`#[cfg(any(test, feature = "test-support"))]`).
test-support = []

[dependencies]
# Copy the exact version lines from src-tauri/Cargo.toml for every crate the moved code uses.
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "2"
chrono = { version = "0.4", features = ["serde"] }
unicode-normalization = "0.1"
rrule = "0.14"

[dev-dependencies]
```

`src-tauri/core/src/lib.rs`:

```rust
//! PowerToDo's core without Tauri: the model and its rules (`domain`), errors (`error`), the
//! xlsx store (`store`) and the platform-free part of the sync (`sync`). The desktop and iOS app
//! (`src-tauri`) and the Duet MCP server (`powertodo-mcp`, spec 2026-12-03) both use it.

pub mod domain;
pub mod error;
```

- [ ] **Step 3: Move `error` and `domain`.**

```bash
mkdir -p src-tauri/core/src
git mv src-tauri/src/error.rs src-tauri/core/src/error.rs
git mv src-tauri/src/domain src-tauri/core/src/domain
```

In `src-tauri/src/lib.rs`, replace `pub mod domain;` and `pub mod error;` with:

```rust
pub use powertodo_core::{domain, error};
```

Add to `core/Cargo.toml` `[dependencies]` any other crate `domain` or `error` use that `cargo build -p powertodo-core` reports as missing (copy the version from `src-tauri/Cargo.toml`). Add `[dev-dependencies]` the same way for test-only crates.

- [ ] **Step 4: Build and test.**

Run in `src-tauri`: `cargo test --workspace`. Expected: the same number of passing tests as the baseline (split across two crates; add the two `ok. N passed` counts). Fix only `use` paths and visibility:
- In the moved code, `crate::domain` / `crate::error` still resolve (they are at the core root).
- If an app module fails on a `pub(crate)` item of `domain` or `error`, make it `pub`.
- If an app test uses a `#[cfg(test)]` helper of `domain`, change that helper's attribute to `#[cfg(any(test, feature = "test-support"))]` and add to `src-tauri/Cargo.toml`:

```toml
[dev-dependencies]
powertodo-core = { path = "core", features = ["test-support"] }
```

Also run `cargo build` and `cargo check --target aarch64-apple-ios --lib` (if the iOS target is installed; `rustup target list --installed`).

- [ ] **Step 5: Commit.**

```bash
git add -A src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/core src-tauri/src/lib.rs
git commit -m "refactor(core): move error and domain into the powertodo-core crate"
```

---

### Task 2: `store` and the platform-free `sync`

**Files:**
- Move: `src-tauri/src/store/` → `src-tauri/core/src/store/`; `src-tauri/src/sync/{mod,backend,base,engine,merge,state,tls,webdav}.rs` → `src-tauri/core/src/sync/`
- Create: `src-tauri/core/src/sync/resolve.rs`, a new small `src-tauri/src/sync/mod.rs`
- Modify: `src-tauri/core/src/lib.rs`, `src-tauri/core/Cargo.toml`, `src-tauri/src/lib.rs`, `src-tauri/src/sync/tailnet.rs`, `src-tauri/core/src/sync/webdav.rs`, `src-tauri/core/src/sync/mod.rs`

**Interfaces:**
- Consumes: Task 1's crate.
- Produces: `powertodo_core::store::*`, `powertodo_core::sync::{backend, base, engine, merge, resolve, state, tls, webdav}` and the `sync` root items (`sha256_hex`, `is_sync_target`, `is_comment_key`, `is_doc_key`, `is_attachment_key`, `conflict_name`, `plan`, the `engine` re-exports). Plan 2 builds on exactly these.

`store` and `sync` move together because they use each other (`sync` uses `store` everywhere; `store::attachments` uses `sync::sha256_hex`).

- [ ] **Step 1: Move the files.**

```bash
git mv src-tauri/src/store src-tauri/core/src/store
mkdir -p src-tauri/core/src/sync
for f in mod backend base engine merge state tls webdav; do git mv src-tauri/src/sync/$f.rs src-tauri/core/src/sync/$f.rs; done
```

(`gdrive.rs`, `oauth.rs`, `secrets.rs`, `tailnet.rs`, `tailnet_inproc.rs` stay in `src-tauri/src/sync/`.)

- [ ] **Step 2: `ResolveError` to core.**

Create `src-tauri/core/src/sync/resolve.rs` with the enum cut from `src-tauri/src/sync/tailnet.rs` (keep its doc comment, derive list and messages exactly):

```rust
//! Why a NAS host name could not be turned into a tailnet address. Produced by the tailnet node
//! (the app's sidecar or in-process node, or the server's own resolver) and read by
//! [`super::webdav::resolve_nas_url`].

#[derive(Debug, thiserror::Error)] // copy the exact derives from tailnet.rs
pub enum ResolveError {
    #[error("not in the tailnet")]
    NotInTailnet,
    #[error("Tailscale is not running")]
    NotRunning,
    #[error("timed out")]
    Timeout,
    #[error("{0}")]
    Failed(String),
}
```

In `src-tauri/src/sync/tailnet.rs`, delete the enum and add `pub use crate::sync::resolve::ResolveError;` near its other `use` lines. In `src-tauri/core/src/sync/webdav.rs`, change `use super::tailnet::ResolveError;` to `use super::resolve::ResolveError;`.

- [ ] **Step 3: The two `sync` roots.**

`src-tauri/core/src/sync/mod.rs` (the moved file): replace the module list

```rust
pub mod backend;
pub mod base;
pub mod engine;
pub mod gdrive;
pub mod merge;
pub mod oauth;
pub mod secrets;
pub mod state;
pub mod tailnet;
pub mod tailnet_inproc;
pub mod tls;
pub mod webdav;
```

with

```rust
pub mod backend;
pub mod base;
pub mod engine;
pub mod merge;
pub mod resolve;
pub mod state;
pub mod tls;
pub mod webdav;
```

and add one line to its module doc: 「Google Drive, the Google OAuth, the keychain and the Tailscale node live in the app (`src-tauri/src/sync/`), which re-exports this module.」 (in English, as a `//!` line).

New `src-tauri/src/sync/mod.rs`:

```rust
//! The app's sync module: everything from `powertodo_core::sync` (engine, merge, WebDAV, the
//! record of the last sync) plus the parts that need the OS or build-time secrets: Google Drive
//! and its OAuth, the keychain, and the Tailscale node (desktop sidecar, iOS in-process).

pub use powertodo_core::sync::*;

pub mod gdrive;
pub mod oauth;
pub mod secrets;
pub mod tailnet;
pub mod tailnet_inproc;
```

`src-tauri/core/src/lib.rs`: add `pub mod store;` and `pub mod sync;`. `src-tauri/src/lib.rs`: replace `pub mod store;` with `store` added to the `pub use powertodo_core::{...}` line (keep `pub mod sync;`, which is now the small app module).

- [ ] **Step 4: Dependencies.**

Add to `src-tauri/core/Cargo.toml` `[dependencies]` each crate the moved code uses, copying the version and features from `src-tauri/Cargo.toml`: `calamine`, `rust_xlsxwriter`, `tempfile`, `tokio`, `notify`, `sha2`, `rand`, `base64`, `reqwest`, `rustls`, `quick-xml`, `percent-encoding`, `url`, and any other one `cargo build -p powertodo-core` asks for. Copy the comment block above `reqwest` too. Add `[dev-dependencies]` (`tokio` with its test features, `wiremock`, `tempfile`, …) as `cargo test -p powertodo-core` asks. Do NOT add `tauri*`, `keyring*`, `apple-native-keyring-store` or `objc2*` to core; if core code seems to need one, stop and report it (it means a file that should stay in the app was moved).

Remove from `src-tauri/Cargo.toml` only dependencies the app no longer uses at all (check with `cargo build` after removing; when unsure, keep them).

- [ ] **Step 5: Build and fix visibility.**

Run `cargo build -p powertodo-core`, then `cargo build`, then `cargo test --workspace` in `src-tauri`. Fix only:
- `pub(crate)` items in core that the app uses (`gdrive.rs`, `oauth.rs`, `secrets.rs`, `tailnet*.rs`, `commands/`, `scheduler/`, `calendar/`, `platform/`, `lib.rs`): make them `pub`. List each in the report.
- `#[cfg(test)]` helpers in core used by app tests: `#[cfg(any(test, feature = "test-support"))]` and the dev-dependency feature (Task 1 Step 4). List each.
- Test fixtures: tests that read `tests/fixtures` stay in the app (`commands/update.rs`, `sync/tailnet.rs`); if a moved test reads a fixture via `CARGO_MANIFEST_DIR`, point it at `../tests/fixtures` and list it.
- A name clash from `pub use powertodo_core::sync::*` next to the app's `pub mod`s: report it rather than renaming public items.

Expected: the same total of passing tests as the Task 1 baseline.

- [ ] **Step 6: Commit.**

```bash
git add -A src-tauri
git commit -m "refactor(core): move store and the platform-free sync into powertodo-core"
```

---

### Task 3: Guard, CI, iOS and docs

**Files:**
- Create: `scripts/check-core-deps.sh`
- Modify: `.github/workflows/ci.yml`, `CLAUDE.md`, `docs/internal/architecture.md`

- [ ] **Step 1: The guard script (write it, see it catch a forbidden crate, then pass).**

`scripts/check-core-deps.sh`:

```bash
#!/usr/bin/env bash
# Fails when powertodo-core (src-tauri/core) depends on Tauri, the OS keychain crates or the
# Apple ObjC crates, directly or through another crate. The Duet MCP server builds on this
# crate for Linux arm64 without GUI libraries (spec 2026-12-03).
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"
forbidden='^(tauri|tauri-[a-z0-9-]+|keyring|keyring-core|apple-native-keyring-store|objc2|objc2-foundation|webkit2gtk|gtk|wry|tao) '
tree=$(cargo tree -p powertodo-core -e normal --prefix none --target all)
if bad=$(printf '%s\n' "$tree" | grep -E "$forbidden" | sort -u) && [ -n "$bad" ]; then
  echo "powertodo-core must not depend on:" >&2
  printf '%s\n' "$bad" >&2
  exit 1
fi
echo "powertodo-core: no Tauri, keychain or ObjC dependencies"
```

`chmod +x scripts/check-core-deps.sh`. Check that it catches a violation: temporarily add `tauri = "2"` to `core/Cargo.toml` `[dependencies]`, run the script (Expected: exit 1 listing `tauri ...`), then remove the line and run it again (Expected: the success line). Record both outputs in the report.

- [ ] **Step 2: CI.** In `.github/workflows/ci.yml`:
- `cargo test --manifest-path src-tauri/Cargo.toml` → add `--workspace`.
- If a `cargo clippy` step exists, add `--workspace` to it.
- Add a step after the build on `ubuntu-latest` only (the rust job runs on 3 OSes; use `if: runner.os == 'Linux'`): `- run: scripts/check-core-deps.sh`.
- Add a step on Linux only that builds the core crate alone, proving it needs no GUI packages: `- run: cargo build --manifest-path src-tauri/Cargo.toml -p powertodo-core`.

- [ ] **Step 3: iOS check.** Run `cargo check --manifest-path src-tauri/Cargo.toml --target aarch64-apple-ios --lib` (the CI step) and, on this Mac, `scripts/ios-build.sh sim <a booted simulator UDID from xcrun simctl list devices booted>` or `scripts/ios-build.sh device` if a simulator is not available. Expected: build succeeds. Do not install on a device. Record the result.

- [ ] **Step 4: Docs.**
- `CLAUDE.md`: in 「構成」, under `src-tauri/`, add a line `  core/             Tauri を使わない部分 (domain、store、同期のエンジンと WebDAV)。crate は powertodo-core` and change `src/domain/`, `src/store/` lines to point at `core/src/...`; in 「コマンド」 change `cd src-tauri && cargo test` to `cd src-tauri && cargo test --workspace`.
- `docs/internal/architecture.md`: in the 「Rust (`src-tauri/src/`)」 table, add a lead sentence that `domain/`、`store/`、`error.rs` and the engine, merge, base, state, TLS and WebDAV parts of `sync/` live in `src-tauri/core/src/` (crate `powertodo-core`), and that the app's `sync/` keeps Google Drive, OAuth, the keychain and Tailscale. Keep the rest of the table.
- Run `npm run test:docs` (from the repo root; `npm ci` first if `node_modules` is missing).

- [ ] **Step 5: Full checks.** In `src-tauri`: `cargo test --workspace`, `cargo build`, `cargo clippy --workspace --all-targets -- -D warnings` (Expected: only the 4 known pre-existing errors, same locations), `scripts/check-core-deps.sh`. From the root: `npm run test:docs`.

- [ ] **Step 6: Commit.**

```bash
git add scripts/check-core-deps.sh .github/workflows/ci.yml CLAUDE.md docs/internal/architecture.md
git commit -m "build(core): guard the core crate's dependencies, run workspace tests in CI, document the crate"
```
