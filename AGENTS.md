# Rainstaller Agent Guide

## Crate layout

- `crates/rainstaller-core`: async engine (catalog, Steam detection, HTTPS downloads, archive extraction, deployment, reconciliation, self-updater). Uses `thiserror` `AppError`; never add `anyhow`. Run blocking `fs`, `zip`, `sha2`, and Win32 calls inside `tokio::task::spawn_blocking`. Thread `CancellationToken` through async and blocking loops.
- `crates/rainstaller-ui`: native Windows GPUI (`gpui-kit`) binary (`Rainstaller.exe`). `bridge.rs` owns the Tokio runtime and forwards `CoreEvent` via `async-channel`. Keep `anyhow` at the binary edge.
- Docs: `docs/PRODUCT.md` (scope), `docs/DESIGN.md` (architecture, tokens, key decisions).

## Verification

Run before finishing any code change:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For UI, `build.rs`, or release changes, also run:

```powershell
cargo build --release -p rainstaller-ui
```

## Catalog v2 invariants

- `schemaVersion` must equal `2`; default R2 URL is `https://dl.reir.in/rainstaller/v2/catalog.json`.
- HTTPS only for catalog, downloads, redirects (max 10), and self-updates. Cap catalog at 16 MiB, release JSON at 4 MiB, checksums at 4 KiB.
- `download.urls` must be non-empty, unique mirror URLs; `sizeBytes > 0` and lowercase 64-hex `sha256` are mandatory.
- `requires`, `conflicts`, and `recommends` must be duplicate-free, non-self, same-game, and pairwise disjoint. `requires` must be acyclic with no transitive conflicting pair.
- Enforce `minAppVersion` guards (`requires_app_update`) and symmetric `conflicts[]` checks (`ERR_MOD_CONFLICT`) on install, enable, and update.
- `archiveRoot`/`stripComponents` must leave >=1 staged file; strip root Thunderstore metadata case-insensitively.

## UI token and motion rules

- Use `ShellPalette` (`crates/rainstaller-ui/src/theme.rs`) across all 6 `(Light/Dark) × (Mica/MicaAlt/Solid)` modes; never hardcode raw surface colors in views.
- `chrome_bg` is transparent over `Mica`/`MicaAlt` and `window_bg` over `Solid`. Keep `layer`, `layer_strong`, and `control_face` translucent, `flyout` opaque, and tooltips shadow-free.
- Reuse Fluent helpers in `controls.rs` and `segmented.rs`.
- Radii: `4px` control/segment item, `5px` segment pill, `6px` card/segment track, `8px` surface, `13px` pill.
- Typography: `LABEL_WEIGHT = FontWeight::MEDIUM`, tabular digits (`tnum`). Keep segmented labels `FontWeight::NORMAL`.
- Motion: zero-bounce cubic-bezier (`167ms` `ease_out`, `250ms` `ease_move`); always respect `effective_reduce_motion`.
