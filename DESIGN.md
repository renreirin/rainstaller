# Rainstaller — Design System (`DESIGN.md`)

> **Style:** Dark-Mode-Only Precision Neumorphism + Frosted Glassmorphism
> **Signature Palette:** Snowberry Monochrome (`#e6fffc`) on Deep Slate-Teal (`#10171a`)
> **Surface Mode:** Operate (calm, high-density desktop mod utility)
> **Related Docs:** [PRODUCT.md](PRODUCT.md) · [docs/design.md](docs/design.md)

---

## 1. Visual Philosophy

Rainstaller is a **calm, machined dark-mode desktop utility** — tactile where you press, frosted where layers float, and high-density where you scan:

- **Snowberry Monochrome commitment:** Snowberry White (`#e6fffc`) serves as both primary luminous ink and the sole brand accent (primary CTAs, active switches, focus rings, specular rims, selection washes). Semantic status colors (`success`, `warning`, `danger`) are the only other chromatic focal points.
- **One material per spatial job:**
  - **Neumorphism (Precision Machined)** owns persistent workspace controls and wells — tight dual shadows (`3–6px`) plus crisp `1px` top-left `#e6fffc` specular catchlights on raised controls (`#151f23`), paired with recessed wells (`#0b1114`) for inputs, tracks, and pressed states.
  - **Glassmorphism (Frosted Overlays)** owns floating and layered chrome — `ModDrawer`, `ActionDialog`, `Tooltip`, sticky `GameHeader`, and the active-transfer footer pill refract a faint `4–6%` radial Snowberry atmospheric mist cast on the canvas.
  - **Clean scannable rows:** `ModRow` stays flat and high-density with subtle hover/selected elevation — zero per-row blur or chunky card bevels so 60+ row lists stay crisp at 60fps in WebView2.
- **Dark-mode-only with zero dead theme CSS:** All tokens live directly on `:root` with `color-scheme: dark !important`. No `[data-theme]` selectors, no Appearance switcher in Settings, and no light-mode fallbacks.

---

## 2. Color & Material Token System (Dark-Mode-Only)

All text/surface pairings meet or exceed **WCAG 2.1 AA (4.5:1)** for normal text and **3:1** for UI controls. All tokens are declared directly on `:root` in `frontend/src/app.css`.

### 2.1 Ground & Tactile Neumorphic Surfaces

| Token | Value | Role |
| :--- | :--- | :--- |
| `--bg-canvas` | `#10171a` | Primary workspace canvas (carries subtle Snowberry radial mist) |
| `--bg-canvas-mist` | `radial-gradient(ellipse 68% 52% at 18% -10%, rgba(230, 255, 252, 0.055), transparent 65%), radial-gradient(ellipse 52% 48% at 96% 108%, rgba(230, 255, 252, 0.04), transparent 60%)` | Low-noise ambient mist enabling visible glass refraction |
| `--bg-sidebar` | `#0d1417` | Quiet machined left sidebar bay |
| `--bg-surface` | `#151f23` | Extruded neumorphic controls, active sidebar pill, stat/folder cards, secondary buttons |
| `--bg-surface-hover` | `#1a262b` | Hover lift on raised surfaces and mod rows |
| `--bg-inset` | `#0b1114` | Recessed wells: search input, segmented filter track, OFF switch track, progress tracks, path boxes |

### 2.2 Frosted Glassmorphic Surfaces

| Token | Value | Role |
| :--- | :--- | :--- |
| `--bg-glass` | `rgba(18, 28, 32, 0.72)` | Sticky `GameHeader` bar and sidebar active-transfer footer pill |
| `--bg-glass-elevated` | `rgba(19, 30, 35, 0.82)` | Floating overlays: `ModDrawer`, `ActionDialog`, `Tooltip` |
| `--glass-blur` | `16px` | Backdrop blur for sticky chrome & tooltips |
| `--glass-blur-heavy` | `22px` | Backdrop blur for `ModDrawer` and `ActionDialog` |
| `--glass-rim` | `rgba(230, 255, 252, 0.14)` | Luminous outer/top hairline edge on frosted glass layers |

### 2.3 Snowberry White Ink & Primary Accent

| Token | Value | Role / Contrast |
| :--- | :--- | :--- |
| `--brand` | **`#e6fffc`** | **Snowberry White** — primary CTA fill, active switch ON track, progress fill, focus rings, active tab text |
| `--brand-hover` | `#f4fffe` | Primary button hover peak |
| `--brand-foreground` | `#071918` | Ink/icons on `--brand` fills (**17.3:1** WCAG AAA) |
| `--brand-soft` | `rgba(230, 255, 252, 0.09)` | Selected mod row wash, active pill tint, progress track tint |
| `--brand-soft-hover` | `rgba(230, 255, 252, 0.15)` | Text selection highlight, hover on Snowberry washes |
| `--brand-glow` | `rgba(230, 255, 252, 0.18)` | Tight tactile ambient glow on ON switch & primary CTA hover |
| `--text-primary` | `#e6fffc` | Headings, mod names, primary labels (**16.6:1** on `#10171a`) |
| `--text-secondary` | `#9ab5b8` | Summaries, descriptions, helper copy (**8.5:1** on `#10171a`) |
| `--text-muted` | `#7b989c` | Metadata, versions, file sizes, section headers (**5.0:1+** on `#1a262b` & `#151f23`) |

### 2.4 Borders, Tactile Shadows & Glass Elevation

| Token | Value | Role |
| :--- | :--- | :--- |
| `--border` | `rgba(230, 255, 252, 0.07)` | Hairline `1px` mod row & section dividers |
| `--border-strong` | `rgba(230, 255, 252, 0.14)` | Interactive outlines, glass edges, active pills |
| `--neo-raised` | `3px 3px 7px rgba(4, 8, 10, 0.62), -2px -2px 5px rgba(230, 255, 252, 0.045), inset 0 1px 0 rgba(230, 255, 252, 0.07)` | Cards, secondary buttons, active sidebar pill |
| `--neo-raised-sm` | `2px 2px 5px rgba(4, 8, 10, 0.56), -1px -1px 4px rgba(230, 255, 252, 0.04), inset 0 1px 0 rgba(230, 255, 252, 0.06)` | Compact pills, folder chips, segmented active thumb |
| `--neo-inset` | `inset 2px 2px 5px rgba(3, 6, 8, 0.72), inset -1px -1px 4px rgba(230, 255, 252, 0.035)` | Inputs, filter tracks, OFF switch track, path boxes |
| `--neo-pressed` | `inset 2px 2px 4px rgba(3, 6, 8, 0.78), inset -1px -1px 3px rgba(230, 255, 252, 0.03)` | `:active` press detent on neumorphic buttons |
| `--shadow-glass` | `0 18px 44px -10px rgba(2, 5, 7, 0.72), 0 4px 12px rgba(2, 5, 7, 0.42), inset 0 1px 0 rgba(230, 255, 252, 0.12)` | `ModDrawer` and `ActionDialog` floating elevation |
| `--shadow-tooltip` | `0 10px 24px -6px rgba(2, 5, 7, 0.68), inset 0 1px 0 rgba(230, 255, 252, 0.14)` | Floating `Tooltip` popover |
| `--scrim` | `rgba(5, 10, 12, 0.54)` | Modal/drawer backdrop scrim |

### 2.5 Semantic Status & Control Tokens

| Token | Value | Role |
| :--- | :--- | :--- |
| `--success` / `--success-soft` | `#4ade80` / `rgba(74, 222, 128, 0.12)` | Verified folder, enabled status, remote catalog |
| `--warning` / `--warning-soft` | `#fbbf24` / `rgba(251, 191, 36, 0.12)` | Update available, drifted files, offline cache notice |
| `--danger` / `--danger-soft` | `#fb7185` / `rgba(251, 113, 133, 0.12)` | Errors, file conflicts, destructive badges & alerts |
| `--danger-foreground` | `#28060c` | Ink on solid `--danger` buttons (**7.1:1** WCAG AAA) |
| `--switch-thumb-off` | `#b8d4d3` | Machined thumb when switch is OFF (on `--bg-inset`) |
| `--switch-thumb-on` | `#071918` | Crisp obsidian thumb when switch is ON (on `--brand`) |
| `--scrollbar-thumb` | `rgba(230, 255, 252, 0.14)` | Custom thin dark scrollbar thumb |
| `--scrollbar-thumb-hover` | `rgba(230, 255, 252, 0.28)` | Scrollbar thumb hover |

---

## 3. Typography

Bundled offline via `@fontsource-variable/geist` and `@fontsource-variable/geist-mono` for deterministic rendering on every Windows machine.

| Scale | Font | Size / Line Height | Weight | Tracking | Usage |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Page Title** | Geist | `20px` / `28px` | `600` | `-0.02em` | Game title, Settings title |
| **Drawer Title** | Geist | `16px` / `24px` | `600` | `-0.015em` | Mod name in detail drawer |
| **Section Label** | Geist | `11px` / `16px` | `600` | `+0.06em` | Uppercase sidebar section headers (`GAMES`) |
| **Body / Row Title** | Geist | `14px` / `20px` | `500` | `-0.005em` | Mod titles, navigation items |
| **Body Secondary** | Geist | `13px` / `19px` | `400` | `0` | Mod summaries, descriptions, helper copy |
| **Meta / Mono** | Geist Mono | `12px` / `16px` | `400` | `0` | Version tags (`v1.2.0`), paths, sizes, SHA-256, `tabular-nums` |

- All dynamic numbers (percentages, MB/s, ETA, mod/update counts) MUST use `font-variant-numeric: tabular-nums`.

---

## 4. Layout, Spacing & Material Allocation

### 4.1 Window Geometry & Grid
- **Window Title:** `Rainstaller`
- **Default / Minimum:** `1080 × 720` (resizable) / `880 × 600` minimum
- **Sidebar width:** `220px` fixed (`1px` right border `--border`, recessed `--bg-sidebar`)
- **Header height:** `64px` sticky (`--bg-glass` + `backdrop-filter: blur(var(--glass-blur))`)
- **Detail Drawer width:** `380px` slide-over anchored right (`--bg-glass-elevated` + `blur(var(--glass-blur-heavy))`)
- **Base grid:** `4px` (`8px` tight, `12px` compact, `16px` standard, `24px` section padding)
- **Radii:** `8px` inputs/small buttons/chips, `10px` nav pills/cards, `12px` panels/dialogs, `9999px` toggles/badges/status dots

### 4.2 Material Map

| Surface / Component | Material Role | Visual Recipe |
| :--- | :--- | :--- |
| App Canvas (`.rs-main`) | Atmospheric Dark Ground | `--bg-canvas` + `--bg-canvas-mist` radial gradients |
| `Sidebar` | Machined Bay | `--bg-sidebar`, active game/settings pill extruded (`--bg-surface` + `--neo-raised` + `--border-strong`), transfer footer frosted (`--bg-glass` + `blur(16px)`) |
| `GameHeader` & Settings Header | Frosted Sticky Chrome | `--bg-glass` + `backdrop-filter: blur(16px)`, bottom `--glass-rim`, folder chip extruded (`--bg-surface` + `--neo-raised-sm`) |
| `ModToolbar` | Recessed Track + Wells | Segmented filter track `--bg-inset` + `--neo-inset`; active filter tab extruded (`--bg-surface` + `--neo-raised-sm` + `#e6fffc` text); search input carved well (`--bg-inset` + `--neo-inset`) |
| `ModRow` | Clean High-Density Row | Transparent over canvas, hairline `--border` bottom; hover `--bg-surface-hover` (subtle); selected `--brand-soft` with crisp top/bottom `--border-strong` (no per-row blur) |
| `ModDrawer` | Frosted Floating Panel | `--bg-glass-elevated` + `backdrop-filter: blur(22px)`, left `--glass-rim`, `--shadow-glass`, internal cards (`dep`, `files`, `verify`) carved `--bg-inset` + `--neo-inset` |
| `ActionDialog` / `ui/Dialog` | Frosted Modal | `--bg-glass-elevated` + `backdrop-filter: blur(22px)`, `1px solid var(--glass-rim)`, `--shadow-glass`, recessed detail lists (`--bg-inset` + `--neo-inset`) |
| `ui/Tooltip` | Frosted Popover | `--bg-glass-elevated` + `backdrop-filter: blur(16px)`, `1px solid var(--glass-rim)`, `--shadow-tooltip` |
| `SettingsView` | Machined Cards & Wells | **No Appearance section.** Game folder items, stat cards, and update card use `--bg-surface` + `--neo-raised-sm`; path boxes & progress tracks use `--bg-inset` + `--neo-inset` |

### 4.3 Shell Blueprint
```text
┌──────────────────┬──────────────────────────────────────────────────┐
│  Rainstaller     │  GTFO   [● C:\...\GTFO ↗]   [↻]  [Update All 2]  │ ← Frosted Glass Header
│                  ├──────────────────────────────────────────────────┤
│  GAMES           │  [(All 12) Installed 4  Updates 2]   [Search /]  │ ← Carved Neo Wells
│  ┌────────────┐  │                                                  │
│  │● GTFO     4│  │  BepInExPack  Framework         v3.2.2  [ON]  ›  │
│  └────────────┘  │  Core Unity modding framework                    │
│    R.E.P.O.  2   │  ──────────────────────────────────────────────  │
│    Lethal Co —   │  BetterHUD    Update 1.2 → 1.3  [Upd.]  [ON]  ›  │ ← Clean Scannable Rows
│                  │  Cleaner stamina & ammo indicators               │
│  (future: Tools) │  ──────────────────────────────────────────────  │
│                  │  PingPlus                       1.4 MB [Install] │ ← Snowberry Primary CTA
│ ──────────────── │  Lightweight directional ping                    │
│  ░↓ 1 active 64% │  (Frosted Glass transfer pill)                   │
│  ⚙ Settings v0.1 │  (Row click → 380px Frosted Glass Drawer)        │
└──────────────────┴──────────────────────────────────────────────────┘
```

---

## 5. Motion & Transition Choreography

Built with **Svelte 5 native transitions** (`svelte/transition`, `svelte/animate`, `svelte/easing`) — zero extra animation packages.

| Interaction | Transition | Timing |
| :--- | :--- | :--- |
| **Slide-Over Detail Drawer** | `fly={{ x: 28, duration: 200, easing: cubicOut }}` + backdrop `fade={{ duration: 150 }}` | `200ms` in / `160ms` out |
| **Confirm / Conflict Dialog** | `scale={{ start: 0.96, duration: 160, easing: cubicOut }}` + `fade` | `160ms` |
| **View Switch (Game / Settings)** | Subtle content `fade={{ duration: 120 }}` | `120ms` |
| **Mod Row Filter Reflow** | `animate:flip={{ duration: 180, easing: cubicOut }}` (lists ≤ 60 rows) | `180ms` |
| **Inline Progress Bar Reveal** | `slide={{ duration: 150, easing: cubicOut }}` + smooth width transition | `150ms` |
| **Toggle Switch Thumb** | CSS `transform 150ms cubic-bezier(0.2, 0.8, 0.2, 1)` | `150ms` |
| **Neumorphic Button Detent** | CSS `box-shadow`, `background-color`, `transform` (`120ms ease`) shifting `--neo-raised` → `--neo-pressed` on `:active` | `120ms` |

### Reduced Motion
When `@media (prefers-reduced-motion: reduce)` is active, all fly/flip/scale durations drop to `0ms` and CSS transitions clamp to `60ms`.

---

## 6. Component Specifications (`bits-ui` + Tailwind v4)

1. **Buttons (`ui/Button.svelte`)**
   - **`primary`:** Solid Snowberry White (`--brand`), ink `--brand-foreground` (`#071918`), crisp specular shadow + tight hover glow (`--brand-glow`), subtle press detent on `:active`.
   - **`secondary`:** Extruded neumorphic surface (`--bg-surface`, `--neo-raised-sm`, `1px solid var(--border)`), lifts to `--bg-surface-hover` on hover, sinks to `--neo-pressed` on `:active`.
   - **`ghost`:** Transparent resting state; subtle `--bg-surface` + `--border` on hover; `--neo-pressed` on `:active`.
   - **`danger`:** Solid `--danger` (`#fb7185`) with `--danger-foreground` (`#28060c`), zero `[data-theme]` selector overrides.
2. **Toggle Switch (`ui/Switch.svelte` via `bits-ui`)**
   - `38×21px` recessed pill track: `OFF` uses `--bg-inset` + `--neo-inset` + `1px solid var(--border)` with `--switch-thumb-off`; `ON` lights up `--brand` (`#e6fffc`) with `--brand-glow` and `--switch-thumb-on` (`#071918`).
   - Disabled & subtly pulsing during in-flight enable/disable filesystem operations.
3. **Inputs (`ui/Input.svelte`)**
   - Carved neumorphic well (`--bg-inset`, `--neo-inset`, `1px solid var(--border)`), `#e6fffc` text, `--text-muted` placeholder, luminous `--brand` border/ring on `:focus-visible`.
4. **Badges (`ui/Badge.svelte`)**
   - Pill shape (`9999px`), subtle `1px` translucent tint border matching tone (`neutral` uses `--bg-inset` + `--border`; `brand` uses `--brand-soft` + `--brand`; `success`/`warning`/`danger` use their `-soft` fills and high-contrast ink).
5. **Mod Row (`ModRow.svelte`)**
   - Height `~60px`, padding `12px 16px`, bottom hairline `--border`.
   - Hover shifts to `rgba(230, 255, 252, 0.035)`; selected (drawer open) applies `--brand-soft` wash with crisp `--border-strong` framing (no one-sided left bar).
   - While downloading/extracting, a `3px` progress bar (`--brand` fill over `--bg-inset` track) slides in flush along the bottom edge.
6. **Slide-Over Detail Drawer (`ModDrawer.svelte`)**
   - Frosted glass surface (`--bg-glass-elevated`, `backdrop-filter: blur(22px)`, `--shadow-glass`, `1px solid var(--glass-rim)` left edge).
   - Preserves all 6 sections (Header, Primary Action Bar, About, Dependencies, Deployed Files, Danger Zone) with carved `--bg-inset` containers for dependency/file/verify lists.
7. **Game Header (`GameHeader.svelte`)**
   - Sticky `64px` frosted glass bar (`--bg-glass`, `blur(16px)`, bottom `--glass-rim`).
   - Folder chip uses `--bg-surface` + `--neo-raised-sm` (or `--warning-soft` border/tint when missing/unverified).
8. **Action & Confirmation Dialog (`ActionDialog.svelte` + `ui/Dialog.svelte`)**
   - Frosted glass modal (`--bg-glass-elevated`, `blur(22px)`, `1px solid var(--glass-rim)`, `--shadow-glass`) over `--scrim` (`backdrop-filter: blur(4px)`).
9. **Settings View (`SettingsView.svelte`)**
   - **Appearance / Theme Switcher removed.** Four sections remain: **Game Folders**, **Storage**, **Catalog Source**, **About**.
   - Folder rows, storage stat cards, and update card use `--bg-surface` + `--neo-raised-sm`; vault path box and progress bars use `--bg-inset` + `--neo-inset`.

---

## 7. Desktop Polish, Accessibility & Architecture Guardrails

- **App-like interaction:** `user-select: none` on UI chrome; `user-select: text` on file paths, mod descriptions, error details, and inputs.
- **Full keyboard reachability:** Visible `2px` `--brand` (`#e6fffc`) focus rings (`:focus-visible`), full Tab order, Esc closes drawer/dialogs, `Ctrl+,` opens Settings, `Ctrl+R` refreshes catalog, `/` focuses search.
- **Native feel on Windows:** Custom thin dark scrollbars (`--scrollbar-thumb`); `scrollbar-gutter: stable` on scrollable lists.
- **Zero Svelte store & Go logic changes:**
  - All Svelte stores (`frontend/src/lib/stores/*.svelte.ts`) and Go packages (`internal/**`, `app.go`) remain untouched.
  - `frontend/src/app.css` locks dark mode on `:root` with `color-scheme: dark !important` (immune to any legacy `dataset.theme` write from `settingsStore`).
  - `frontend/index.html` drops the inline theme-switching script and hardcodes `color-scheme: dark`.
  - **1-line anti-flash exception:** `main.go` sets Wails `BackgroundColour` to `&options.RGBA{R: 16, G: 23, B: 26, A: 1}` (`#10171a`) so cold launch is dark from frame 0.
