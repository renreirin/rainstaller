# Rainstaller — Design System (`DESIGN.md`)

> **Style:** Modern Minimalist  
> **Signature Palette:** Snowberry White (`#e6fffc`) — Light-first with matching Dark counterpart  
> **Related Docs:** [PRODUCT.md](PRODUCT.md) · [docs/design.md](docs/design.md)

---

## 1. Visual Philosophy

Rainstaller should feel like a **calm, precision utility** rather than a noisy gaming launcher:

- **Restraint over decoration:** Whitespace, hairline 1px dividers, and crisp typography do the hierarchy work — no heavy drop shadows, neon glows, or busy background art.
- **Snowberry White as a signature accent wash:** `#e6fffc` anchors active states, subtle surface washes, and soft emphasis against pure crisp canvases, paired with deep slate-teal ink so contrast stays effortless.
- **High-density clarity without clutter:** Scannable horizontal mod rows replace bulky card grids; secondary details (long descriptions, deployed files, uninstall controls) live in a calm slide-over drawer.
- **Purposeful motion:** Every transition communicates spatial continuity (a drawer sliding in, a row filtering smoothly, a switch gliding) and respects `prefers-reduced-motion`.

---

## 2. Color System

All text/surface pairings are calibrated to meet or exceed **WCAG 2.1 AA (4.5:1)** for normal text and **3:1** for UI controls.

### 2.1 Light Mode (Default — Snowberry White)

| Token | Hex / Value | Role |
| :--- | :--- | :--- |
| `--bg-canvas` | `#ffffff` | Primary workspace & mod list canvas |
| `--bg-sidebar` | `#f4fbfa` | Quiet left sidebar surface |
| `--bg-subtle` | `#f7fbfb` | Input fill, muted pills, hover row tint |
| `--bg-elevated` | `#ffffff` | Slide-over drawer, modal dialogs, popovers |
| `--brand-soft` | **`#e6fffc`** | **Snowberry White** — active nav pill, active segment wash, progress track, selection tint |
| `--brand-soft-hover` | `#d4faf5` | Hover state on Snowberry White interactive surfaces |
| `--brand` | `#0f766e` | Primary action buttons, active toggle track, focus rings |
| `--brand-hover` | `#0d625b` | Primary button hover |
| `--brand-foreground` | `#ffffff` | Text/icons on `--brand` (5.4:1 contrast) |
| `--text-primary` | `#0d1f22` | Headings, mod names, primary labels (>15:1 on white & `#e6fffc`) |
| `--text-secondary` | `#425d61` | Summaries, secondary copy (>6.7:1) |
| `--text-muted` | `#556f73` | Metadata, file sizes, version tags (>5.1:1) |
| `--border` | `#d9ecea` | Hairline 1px layout & row dividers |
| `--border-strong` | `#b8dad6` | Input borders, button outlines |
| `--success` / `--success-soft` | `#0e7a56` / `#e8f8f1` | Verified folder, enabled status |
| `--warning` / `--warning-soft` | `#9a5708` / `#fef6e4` | Update available, drifted files, offline cache notice |
| `--danger` / `--danger-soft` | `#be2b3c` / `#fdecef` | Errors, file conflicts, destructive confirm |

### 2.2 Dark Mode (Optional — System / Light / Dark)

A deep slate-teal dark mode where **Snowberry White (`#e6fffc`)** shifts from a soft daylight wash into a luminous mist tint and crisp highlight.

| Token | Hex / Value | Role |
| :--- | :--- | :--- |
| `--bg-canvas` | `#0d1618` | Primary workspace canvas |
| `--bg-sidebar` | `#091113` | Quiet left sidebar surface |
| `--bg-subtle` | `#132023` | Inputs, hover rows, muted pills |
| `--bg-elevated` | `#162529` | Slide-over drawer, dialogs, popovers |
| `--brand-soft` | `rgba(230, 255, 252, 0.11)` | Luminous Snowberry White active wash |
| `--brand-soft-hover` | `rgba(230, 255, 252, 0.16)` | Hover on active wash |
| `--brand` | `#5eead4` | Primary action buttons, active switches |
| `--brand-hover` | `#80f2e0` | Primary button hover |
| `--brand-foreground` | `#062421` | Ink on `--brand` (>12:1 contrast) |
| `--text-primary` | `#eef9f8` | Headings, mod names |
| `--text-secondary` | `#9bb8bb` | Summaries, secondary copy |
| `--text-muted` | `#7c9b9f` | Metadata, versions, file sizes (>5.0:1 on `#0d1618`) |
| `--border` | `rgba(230, 255, 252, 0.10)` | Hairline 1px dividers |
| `--border-strong` | `rgba(230, 255, 252, 0.18)` | Input & button outlines |
| `--success` / `--success-soft` | `#4ade80` / `rgba(74, 222, 128, 0.12)` | Verified / Enabled |
| `--warning` / `--warning-soft` | `#fbbf24` / `rgba(251, 191, 36, 0.12)` | Update / Drifted / Offline |
| `--danger` / `--danger-soft` | `#fb7185` / `rgba(251, 113, 133, 0.12)` | Errors / Conflicts / Uninstall |

---

## 3. Typography

Bundled offline via `@fontsource-variable/geist` and `@fontsource-variable/geist-mono` so rendering is identical on every Windows machine.

| Scale | Font | Size / Line Height | Weight | Tracking | Usage |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Page Title** | Geist | `20px` / `28px` | `600` | `-0.02em` | Game title, Settings title |
| **Drawer Title** | Geist | `16px` / `24px` | `600` | `-0.015em` | Mod name in detail drawer |
| **Section Label** | Geist | `11px` / `16px` | `600` | `+0.06em` | Uppercase sidebar section headers (`GAMES`) |
| **Body / Row Title** | Geist | `14px` / `20px` | `500` | `-0.005em` | Mod titles, navigation items |
| **Body Secondary** | Geist | `13px` / `19px` | `400` | `0` | Mod summaries, descriptions, helper copy |
| **Meta / Mono** | Geist Mono | `12px` / `16px` | `400` | `0` | Version numbers (`v1.2.0`), file paths, sizes, SHA-256, `tabular-nums` for percentages |

- All dynamic numbers (percentages, MB/s, ETA, mod counts) MUST use `font-variant-numeric: tabular-nums` so numbers never jitter while downloading.

---

## 4. Layout, Spacing & Elevation

### 4.1 Window Geometry
- **Window Title:** `Rainstaller`
- **Default:** `1080 × 720` (resizable)
- **Minimum:** `880 × 600`
- **Sidebar width:** `220px` fixed (`1px` right border `--border`)
- **Header height:** `64px` sticky (`1px` bottom border `--border`)
- **Detail Drawer width:** `380px` slide-over anchored right (backdrop scrim `rgba(13, 31, 34, 0.14)` light / `rgba(0, 0, 0, 0.42)` dark)

### 4.2 Spacing & Radius
- **Base grid:** `4px` (`8px` tight, `12px` compact, `16px` standard, `24px` section padding).
- **Radii:** `6px` small chips/inputs, `8px` buttons/nav items, `10px` panels/dialogs, `9999px` toggles/status dots.
- **Elevation:** Flat by default using `1px solid var(--border)`. Only floating layers (Detail Drawer, Confirm Dialog, Dropdown Menu) use a soft ambient shadow:
  - Light: `0 12px 32px -8px rgba(13, 31, 34, 0.12), 0 2px 6px rgba(13, 31, 34, 0.05)`
  - Dark: `0 16px 40px -8px rgba(0, 0, 0, 0.55)`

### 4.3 Shell Blueprint
```text
┌──────────────────┬──────────────────────────────────────────────────┐
│  Rainstaller     │  GTFO   [✓ C:\...\GTFO ↗]   [↻]  [Update All 2]  │
│                  ├──────────────────────────────────────────────────┤
│  GAMES           │  (All 12) (Installed 4) (Updates 2)   [Search /] │
│  ┌────────────┐  │                                                  │
│  │● GTFO     4│  │  BepInExPack  Framework         v3.2.2  [ON]  ›  │
│  └────────────┘  │  Core Unity modding framework                    │
│    R.E.P.O.  2   │  ──────────────────────────────────────────────  │
│    Lethal Co —   │  BetterHUD    Update 1.2 → 1.3  [Upd.]  [ON]  ›  │
│                  │  Cleaner stamina & ammo indicators               │
│  (future: Tools) │  ──────────────────────────────────────────────  │
│                  │  PingPlus                       1.4 MB [Install] │
│ ──────────────── │  Lightweight directional ping                    │
│  ↓ 1 active 64%  │                                                  │
│  ⚙ Settings v0.1 │  (Row click → 380px right Slide-Over Drawer)     │
└──────────────────┴──────────────────────────────────────────────────┘
```

---

## 5. Motion & Transition Choreography

Built with **Svelte 5 native transitions** (`svelte/transition`, `svelte/animate`, `svelte/easing`) — zero extra animation packages. Motion is **crisp, swift, and restrained** (`cubicOut` / `expoOut`, never bouncy):

| Interaction | Transition | Timing |
| :--- | :--- | :--- |
| **Slide-Over Detail Drawer** | `fly={{ x: 28, duration: 200, easing: cubicOut }}` + backdrop `fade={{ duration: 150 }}` | `200ms` in / `160ms` out |
| **Confirm / Conflict Dialog** | `scale={{ start: 0.96, duration: 160, easing: cubicOut }}` + `fade` | `160ms` |
| **View Switch (Game / Settings)** | Subtle content `fade={{ duration: 120 }}` | `120ms` |
| **Mod Row Filter Reflow** | `animate:flip={{ duration: 180, easing: cubicOut }}` (lists ≤ 60 rows) | `180ms` |
| **Inline Progress Bar Reveal** | `slide={{ duration: 150, easing: cubicOut }}` + smooth width transition | `150ms` |
| **Toggle Switch Thumb** | CSS `transform 150ms cubic-bezier(0.2, 0.8, 0.2, 1)` | `150ms` |
| **Active Sidebar Pill** | Soft background color transition `120ms ease` | `120ms` |

### Reduced Motion
When `@media (prefers-reduced-motion: reduce)` is active, all transform/fly/flip durations drop to `0ms` and only instant state changes or ultra-brief `60ms` opacity fades occur.

---

## 6. Component Specifications (`bits-ui` + Tailwind v4)

1. **Mod Row (`ModRow.svelte`)**
   - Height `~60px`, padding `12px 16px`, bottom hairline border; hover tints `--bg-subtle`, selected (drawer open) tints `--brand-soft`.
   - Single-line truncated summary beneath title; role pill (`Framework` / `Library`) uses soft neutral tint so status badges remain the only chromatic focal points.
   - Right cluster stays horizontally aligned: status/version meta → secondary action (`Update` / `Repair` / `Cancel`) → primary control (`Install` button OR `bits-ui` Toggle Switch).
   - While downloading/extracting, a `3px` progress bar (`--brand` fill on `--brand-soft` track) slides in flush along the bottom edge of the row.
2. **Toggle Switch (`ui/Switch.svelte` via `bits-ui`)**
   - `36×20px` pill track; `OFF` uses `--border-strong`, `ON` uses `--brand`; crisp white thumb (`--bg-canvas` in dark mode).
   - Disabled & subtly pulsing during an in-flight enable/disable filesystem operation to prevent double-clicks.
3. **Slide-Over Detail Drawer (`ModDrawer.svelte`)**
   - Sections separated by hairline borders:
     1. Header: Mod name, author, version, status badge, close (`×`) button.
     2. Primary action bar: Toggle switch (if installed) + Install / Update / Repair button.
     3. About: Full description & tags.
     4. Dependencies: Clickable list of required mods with live status dots (`Enabled`, `Disabled`, `Not Installed`).
     5. Deployed Files (collapsible): Exact list of relative paths managed in the game folder + backup indicator.
     6. Danger Zone (installed only): `Repair from Vault` and `Uninstall` button.
4. **Game Folder Chip (inside `GameHeader.svelte`)**
   - Compact pill showing verified green dot (or amber warning if missing/unverified) + truncated folder path in Geist Mono.
   - Clicking opens the folder in Windows Explorer; small pencil/folder icon lets the user override the path directly.
5. **Action & Confirmation Dialog (`ActionDialog.svelte` via `bits-ui`)**
   - Used for:
     - **Dependent Warning:** *"BepInExPack is required by 3 active mods (BetterHUD, ...). Disable all 4?"*
     - **File Conflict:** Shows exact colliding file path and owning mod name; never silently overwrites another enabled mod.
     - **Uninstall Confirm:** Plain-English summary confirming game files will be removed, original backups restored, and user configs preserved (with an optional unchecked checkbox *"Also delete modified config files"* when modified configs are detected).
     - **Folder Switch Warning:** Shown if the user changes a game folder while mods are enabled, offering a one-click *"Disable mods & switch folder"* action.

---

## 7. Desktop Polish & Accessibility

- **App-like interaction:** `user-select: none` on UI chrome; `user-select: text` enabled on file paths, mod descriptions, error details, and inputs.
- **Full keyboard reachability:** Visible `2px` `--brand` focus rings (`:focus-visible`), full Tab order, Esc closes drawer/dialogs, `Ctrl+,` opens Settings, `Ctrl+R` refreshes catalog, `/` focuses search.
- **Native feel on Windows:** Custom thin scrollbars matching Light/Dark tokens; `scrollbar-gutter: stable` on the mod list so filtering never shifts layout horizontally.
- **Startup flash prevention:** `main.go` sets Wails `BackgroundColour` to `#ffffff` (Snowberry White light default) and applies persisted theme class before first Svelte paint.
