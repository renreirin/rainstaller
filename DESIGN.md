# Rainstaller — Design System (`DESIGN.md`)

> **Style:** Dark-Mode-Only Spacious Neumorphism + Floating Frosted Glassmorphism
> **Signature Palette:** Snowberry Monochrome (`#e6fffc`) on Deep Slate-Teal (`#10171a`)
> **Surface Mode:** Operate (calm, tactile desktop mod utility with breathing room)
> **Related Docs:** [PRODUCT.md](PRODUCT.md) · [docs/design.md](docs/design.md)

---

## 1. Visual Philosophy

Rainstaller is a **spacious, machined dark-mode desktop instrument** — floating frosted-glass chrome framing tactile extruded Bento cards over an atmospheric slate-teal canvas:

- **Snowberry Monochrome commitment:** Snowberry White (`#e6fffc`) serves as both primary luminous ink and the sole brand accent (primary CTAs, active toggles, focus rings, specular rims, active card catchlights). Semantic status colors (`success`, `warning`, `danger`) remain the only other chromatic focal points.
- **Breathing room so depth actually reads:** Neumorphic dual shadows and frosted glass refraction need outer gutters (`16–20px`) and generous radii (`16–20px`) instead of flush edge-to-edge panes and 1px divider stacks.
- **One material per spatial job:**
  - **Floating Frosted Glass (`blur(16–22px)` + `#e6fffc` rim):** Detached left sidebar rail (`252px`, `20px` radius), floating workspace header capsule (`18px` radius), detached slide-over `ModDrawer` (`20px` radius), `ActionDialog` (`20px` radius), and `Tooltip`.
  - **Extruded Precision Neumorphism:** 2-column responsive Bento mod cards (`16px` radius, 3-zone hierarchy, hover lift, luminous active catchlight), interactive buttons, sidebar active pills, folder chip, and Settings cards.
  - **Carved Inset Wells:** Recessed segmented filter capsule, search bar, card footer meta pills, `44×24px` OFF switch track, progress tracks, and drawer/dialog detail lists.
- **Dark-mode-only with zero dead theme CSS:** All tokens live directly on `:root` with `color-scheme: dark !important`. No `[data-theme]` selectors, no Appearance switcher in Settings, and no light-mode fallbacks.

---

## 2. Color & Material Token System (Dark-Mode-Only)

All text/surface pairings meet or exceed **WCAG 2.1 AA (4.5:1)** for normal text and **3:1** for UI controls. All tokens are declared directly on `:root` in `frontend/src/app.css`.

### 2.1 Ground & Tactile Neumorphic Surfaces

| Token | Value | Role |
| :--- | :--- | :--- |
| `--bg-canvas` | `#10171a` | Primary workspace canvas (also Wails `BackgroundColour` in `main.go`) |
| `--bg-canvas-mist` | `radial-gradient(ellipse 62% 50% at 12% 8%, rgba(230, 255, 252, 0.075), transparent 62%), radial-gradient(ellipse 56% 48% at 88% 12%, rgba(230, 255, 252, 0.05), transparent 60%), radial-gradient(ellipse 58% 52% at 78% 104%, rgba(230, 255, 252, 0.055), transparent 62%)` | Atmospheric Snowberry radial mist behind the shell for visible glass refraction |
| `--bg-sidebar` | `#0d1417` | Recessed backing tone (for deep contrast beneath glass/inset elements) |
| `--bg-surface` | `#151f23` | Extruded neumorphic Bento cards, controls, active nav pill, stat/folder cards |
| `--bg-surface-hover` | `#1a262b` | Hover lift surface on neumorphic cards and controls |
| `--bg-inset` | `#0b1114` | Carved recessed wells: search input, filter track, OFF switch track, card footer pills, progress tracks |

### 2.2 Frosted Glassmorphic Surfaces

| Token | Value | Role |
| :--- | :--- | :--- |
| `--bg-glass` | `rgba(18, 28, 32, 0.68)` | Floating `GameHeader` capsule, Settings header capsule, sidebar active-transfer pill |
| `--bg-glass-elevated` | `rgba(19, 30, 35, 0.78)` | Floating `Sidebar` rail, detached `ModDrawer`, `ActionDialog`, `Tooltip` |
| `--glass-blur` | `16px` | Backdrop blur for floating header capsules & tooltips |
| `--glass-blur-heavy` | `22px` | Backdrop blur for floating sidebar rail, `ModDrawer`, and `ActionDialog` |
| `--glass-rim` | `rgba(230, 255, 252, 0.14)` | Luminous outer/top hairline edge on frosted glass surfaces |

### 2.3 Snowberry White Ink & Primary Accent

| Token | Value | Role / Contrast |
| :--- | :--- | :--- |
| `--brand` | **`#e6fffc`** | **Snowberry White** — primary CTA fill, active switch ON track, progress fill, focus rings, active highlights |
| `--brand-hover` | `#f4fffe` | Primary button hover peak |
| `--brand-foreground` | `#071918` | Ink/icons on `--brand` fills (**17.3:1** WCAG AAA) |
| `--brand-soft` | `rgba(230, 255, 252, 0.09)` | Selected card wash, brand badges, subtle Snowberry tints |
| `--brand-soft-hover` | `rgba(230, 255, 252, 0.15)` | Text selection highlight, hover on Snowberry washes |
| `--brand-glow` | `rgba(230, 255, 252, 0.20)` | Tight tactile ambient glow on ON switch, active dot, and primary CTA hover |
| `--text-primary` | `#e6fffc` | Headings, mod titles, primary labels (**16.6:1** on `#10171a`) |
| `--text-secondary` | `#9ab5b8` | Summaries, descriptions, helper copy (**8.5:1** on `#10171a`) |
| `--text-muted` | `#7b989c` | Author names, metadata, versions, sizes, section headers (**5.0:1+** on `#1a262b` & `#151f23`) |

### 2.4 Borders, Bento Card Depth & Glass Elevation

| Token | Value | Role |
| :--- | :--- | :--- |
| `--border` | `rgba(230, 255, 252, 0.07)` | Hairline structural & card borders |
| `--border-strong` | `rgba(230, 255, 252, 0.15)` | Active borders, glass edges, focused outlines |
| `--neo-card` | `6px 6px 14px rgba(3, 7, 9, 0.72), -3px -3px 10px rgba(230, 255, 252, 0.045), inset 0 1px 0 rgba(230, 255, 252, 0.08)` | Resting Bento mod cards and Settings section cards |
| `--neo-card-hover` | `9px 10px 20px rgba(2, 5, 7, 0.80), -4px -4px 12px rgba(230, 255, 252, 0.065), inset 0 1px 0 rgba(230, 255, 252, 0.14)` | Hover lift on Bento mod cards (`translateY(-2px)`) |
| `--neo-card-active` | `6px 6px 16px rgba(3, 7, 9, 0.74), -3px -3px 10px rgba(230, 255, 252, 0.06), inset 0 1px 0 rgba(230, 255, 252, 0.22)` | Enabled mod cards (luminous Snowberry top catchlight) |
| `--neo-card-selected` | `0 0 0 1px rgba(230, 255, 252, 0.28), 8px 10px 22px rgba(2, 5, 7, 0.80), inset 0 1px 0 rgba(230, 255, 252, 0.22)` | Mod card currently open in `ModDrawer` |
| `--neo-raised` | `4px 4px 9px rgba(4, 8, 10, 0.65), -2px -2px 6px rgba(230, 255, 252, 0.045), inset 0 1px 0 rgba(230, 255, 252, 0.08)` | Active sidebar pill, secondary buttons, medium controls |
| `--neo-raised-sm` | `2px 2px 6px rgba(4, 8, 10, 0.58), -1px -1px 4px rgba(230, 255, 252, 0.04), inset 0 1px 0 rgba(230, 255, 252, 0.07)` | Compact pills, folder chip, active filter tab |
| `--neo-inset` | `inset 2px 2px 6px rgba(3, 6, 8, 0.74), inset -1px -1px 4px rgba(230, 255, 252, 0.035)` | Inputs, filter capsule, OFF switch track, card footer pills, detail lists |
| `--neo-pressed` | `inset 2px 2px 5px rgba(3, 6, 8, 0.80), inset -1px -1px 3px rgba(230, 255, 252, 0.03)` | `:active` press detent on neumorphic buttons |
| `--shadow-glass` | `0 18px 44px -10px rgba(2, 5, 7, 0.72), 0 4px 14px rgba(2, 5, 7, 0.44), inset 0 1px 0 rgba(230, 255, 252, 0.13)` | Floating sidebar rail, header capsule, `ModDrawer`, `ActionDialog` |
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
| **Page Title** | Geist | `22px` / `28px` | `600` | `-0.025em` | Game title, Settings title |
| **Drawer Title** | Geist | `17px` / `24px` | `600` | `-0.015em` | Mod name in detail drawer |
| **Card Title** | Geist | `15px` / `21px` | `600` | `-0.01em` | Mod title on Bento cards |
| **Section Label** | Geist | `11px` / `16px` | `600` | `+0.06em` | Uppercase section headers (`GAMES`, `VAULT`) |
| **Body / Nav Title** | Geist | `14px` / `20px` | `500` | `-0.005em` | Sidebar navigation items, folder names |
| **Body Secondary** | Geist | `13px` / `20px` | `400` | `0` | Mod card 2-line summaries, descriptions, helper copy |
| **Meta / Mono** | Geist Mono | `12px` / `16px` | `400` | `0` | Version pills (`v1.2.0`), paths, sizes, SHA-256, `tabular-nums` |

- All dynamic numbers (percentages, MB/s, ETA, mod/update counts) MUST use `font-variant-numeric: tabular-nums`.

---

## 4. Layout, Spacing & Material Allocation

### 4.1 Window Geometry & Breathing Room
- **Window Title:** `Rainstaller`
- **Default / Minimum:** `1080 × 720` (resizable) / `880 × 600` minimum
- **Outer Shell Frame:** `padding: 16px`, `gap: 20px` between floating sidebar rail and right workspace
- **Floating Sidebar Rail:** `252px` fixed width, `border-radius: 20px`, generous `8px` vertical gaps between `42px` game pills
- **Floating Header Capsule:** `min-height: 68px`, `border-radius: 18px`, `padding: 12px 20px`
- **Bento Mod Grid:** `grid-template-columns: repeat(auto-fill, minmax(320px, 1fr))`, `gap: 16px`, scroll container padded (`4px 8px 24px 4px`) so outer neumorphic shadows never clip (2 columns at `1080px` default, cleanly collapsing to 1 column near `880px` minimum)
- **Detached Detail Drawer:** `380px` wide floating right (`top: 12px; right: 12px; bottom: 12px; border-radius: 20px`)
- **Base grid:** `4px` (`8px` tight, `12px` compact, `16px` standard gutter, `20px` panel padding, `24px` section rhythm)
- **Radii:** `10px` inputs/buttons/chips, `12px` nav pills/banners, `16px` Bento & Settings cards, `18px` header capsules, `20px` floating sidebar/drawer/dialogs, `9999px` toggles/badges/status dots

### 4.2 Material Map

| Surface / Component | Material Role | Visual Recipe |
| :--- | :--- | :--- |
| App Shell (`.rs-shell`) | Atmospheric Dark Canvas | `--bg-canvas` + `--bg-canvas-mist`, `padding: 16px`, `gap: 20px` |
| `Sidebar` | Floating Frosted-Glass Rail | `252px`, `border-radius: 20px`, `--bg-glass-elevated` + `blur(22px)`, `--glass-rim`, `--shadow-glass`; active game pill extruded (`--bg-surface` + `--neo-raised`); transfer pill frosted (`--bg-glass`) |
| `GameHeader` & Settings Header | Floating Frosted-Glass Capsule | `border-radius: 18px`, `--bg-glass` + `blur(16px)`, `--glass-rim`, `--shadow-glass`; folder chip extruded (`--bg-surface` + `--neo-raised-sm`) |
| `ModToolbar` | Open Recessed Controls | Transparent, borderless on canvas; segmented filter capsule (`--bg-inset` + `--neo-inset`, `14px` radius, extruded active tab); carved search well (`--bg-inset` + `--neo-inset`, `12px` radius) |
| `ModRow` (Bento Card) | Extruded 3-Zone Neumorphic Card | `border-radius: 16px`, `--bg-surface`, `--neo-card`, `min-height: 158px`; hover lifts `-2px` (`--neo-card-hover`); enabled mods show subtle Snowberry top specular catchlight + corner frost bloom (`--neo-card-active`); carved footer bar holds author/version pill + `44×24px` switch / Snowberry `Install` CTA |
| `ModDrawer` | Detached Floating Glass Panel | `top/right/bottom: 12px`, `border-radius: 20px`, `--bg-glass-elevated` + `blur(22px)`, `--glass-rim`, `--shadow-glass`, internal lists carved `--bg-inset` + `--neo-inset` |
| `ActionDialog` / `ui/Dialog` | Frosted Glass Modal | `border-radius: 20px`, `--bg-glass-elevated` + `blur(22px)`, `--glass-rim`, `--shadow-glass`, recessed detail lists (`--bg-inset`) |
| `ui/Tooltip` | Frosted Popover | `--bg-glass-elevated` + `blur(16px)`, `--glass-rim`, `--shadow-tooltip` |
| `SettingsView` | Floating Header + Neumorphic Cards | **No Appearance section.** Floating glass header capsule + spacious `16px`-radius neumorphic cards (`--neo-card`) and carved inset path/progress wells |

### 4.3 Shell Blueprint
```text
┌─────────────────────────────────────────────────────────────────────────┐
│  ╭───────────────────╮  ╭─────────────────────────────────────────────╮ │
│  │  💧 Rainstaller   │  │  GTFO   [● C:\...\GTFO ↗]   [↻] [Update 2]  │ │ ← Floating Glass Capsule
│  │                   │  ╰─────────────────────────────────────────────╯ │
│  │  GAMES            │  [(All 12) Installed 4 Updates 2]  [Search   /]  │ ← Open Recessed Toolbar
│  │  ╭─────────────╮  │                                                  │
│  │  │● GTFO      4│  │  ╭──────────────────────╮ ╭────────────────────╮ │
│  │  ╰─────────────╯  │  │ BepInExPack        › │ │ BetterHUD        › │ │
│  │    R.E.P.O.   2   │  │ [Framework]          │ │ [Update 1.2 → 1.3] │ │ ← 2-Col Extruded
│  │    Lethal Co  —   │  │ Core Unity modding   │ │ Cleaner stamina &  │ │   Bento Neo Cards
│  │                   │  │ framework for GTFO.  │ │ ammo indicators.   │ │
│  │                   │  │ ──────────────────── │ │ ────────────────── │ │
│  │                   │  │ v3.2.2         [ON ] │ │ v1.2  [Upd]  [ON ] │ │ ← Carved Footer Bar
│  │                   │  ╰──────────────────────╯ ╰────────────────────╯ │
│  │  ╭─────────────╮  │  ╭──────────────────────╮                        │
│  │  │↓ 1 active 64│  │  │ PingPlus           › │                        │
│  │  ╰─────────────╯  │  │ Lightweight ping...  │                        │
│  │  ⚙ Settings v0.1  │  │ 1.4 MB     [Install] │                        │
│  ╰───────────────────╯  ╰──────────────────────╯                        │
└─────────────────────────────────────────────────────────────────────────┘
```

---

## 5. Motion & Transition Choreography

Built with **Svelte 5 native transitions** (`svelte/transition`, `svelte/animate`, `svelte/easing`) — zero extra animation packages.

| Interaction | Transition | Timing |
| :--- | :--- | :--- |
| **Bento Card Hover Lift** | CSS `transform: translateY(-2px)`, `box-shadow`, `border-color` (`160ms cubic-bezier(0.2, 0.8, 0.2, 1)`) | `160ms` |
| **Bento Grid Filter Reflow** | `animate:flip={{ duration: 200, easing: cubicOut }}` (lists ≤ 60 cards) | `200ms` |
| **Slide-Over Detail Drawer** | `fly={{ x: 28, duration: 200, easing: cubicOut }}` + backdrop `fade={{ duration: 150 }}` | `200ms` in / `160ms` out |
| **Confirm / Conflict Dialog** | `scale={{ start: 0.96, duration: 160, easing: cubicOut }}` + `fade` | `160ms` |
| **View Switch (Game / Settings)** | Subtle content `fade={{ duration: 120 }}` | `120ms` |
| **Inline Progress Bar Reveal** | `slide={{ duration: 150, easing: cubicOut }}` + smooth width transition | `150ms` |
| **Toggle Switch Thumb** | CSS `transform 150ms cubic-bezier(0.2, 0.8, 0.2, 1)` | `150ms` |
| **Neumorphic Button Detent** | CSS `box-shadow`, `background-color`, `transform` shifting `--neo-raised` → `--neo-pressed` on `:active` | `120ms` |

### Reduced Motion
When `@media (prefers-reduced-motion: reduce)` is active, all fly/flip/scale durations drop to `0ms`, card hover translate is disabled, and CSS transitions clamp to `60ms`.

---

## 6. Component Specifications (`bits-ui` + Tailwind v4)

1. **Bento Mod Card (`ModRow.svelte`)**
   - Floating extruded card (`border-radius: 16px`, `min-height: 158px`, `--bg-surface`, `--neo-card`, `border: 1px solid var(--border)`).
   - **3-Zone Anatomy:**
     1. **Header + Badge Rail:** Mod title (`15px`, `600`, `--text-primary`) + right-aligned inspect chevron (`ChevronRight`), followed by wrapping role/status badges (`Framework`, `Update`, `Drifted`, `Vault missing`, `Unlisted`, `Requires newer version`).
     2. **Summary Body:** 2-line clamped description (`-webkit-line-clamp: 2`, `13px/20px`, `--text-secondary`).
     3. **Carved Footer Bar:** Recessed translucent footer (`rgba(11, 17, 20, 0.45)`, `border-top: 1px solid var(--border)`) pairing author + mono version/size pill (or live transfer metrics) on the left with `Cancel`/`Update`/`Repair` + `44×24px` `Switch` or Snowberry `Install` CTA on the right.
   - **States:** Enabled cards gain a faint top-right Snowberry corner frost bloom + luminous top specular rim (`--neo-card-active`); hovered cards lift `-2px` (`--neo-card-hover`); selected cards (drawer open) hold `--neo-card-selected` luminous rim.
   - **Progress:** `3px` Snowberry progress bar slides flush along the card's bottom edge.
2. **Toggle Switch (`ui/Switch.svelte` via `bits-ui`)**
   - Larger tactile `44×24px` pill track: `OFF` uses `--bg-inset` + `--neo-inset` + `1px solid var(--border)` with `18×18px` `--switch-thumb-off`; `ON` illuminates `--brand` (`#e6fffc`) with `--brand-glow` and `--switch-thumb-on` (`#071918`).
   - Disabled & subtly pulsing during in-flight enable/disable filesystem operations.
3. **Buttons (`ui/Button.svelte`)**
   - Rounded (`10px` md, `8px` sm) with crisp tactile detent (`--neo-raised-sm` → `--neo-pressed`). `primary` uses solid Snowberry White (`#e6fffc`) with `#071918` ink; `danger` uses solid `--danger` (`#fb7185`) with `--danger-foreground` (`#28060c`).
4. **Inputs (`ui/Input.svelte`)**
   - Carved neumorphic well (`--bg-inset`, `--neo-inset`, `border-radius: 10px`, `height: 36px`), `#e6fffc` text, `--text-muted` placeholder, luminous `--brand` focus ring.
5. **Floating Frosted Sidebar (`Sidebar.svelte`)**
   - `252px` wide detached rail (`border-radius: 20px`), `70px` brand header with extruded `34×34px` logo tile, `8px` gaps between `42px` game pills, frosted active-transfer status pill, and Settings + version footer.
6. **Floating Header Capsule (`GameHeader.svelte`)**
   - `border-radius: 18px`, `min-height: 68px`, `padding: 12px 20px`, frosted glass surface (`--bg-glass` + `blur(16px)`), extruded `32px` folder chip, Refresh + Snowberry `Update All` button.
7. **Detached Slide-Over Detail Drawer (`ModDrawer.svelte`)**
   - Floating frosted glass panel inset `12px` from top/right/bottom viewport edges (`border-radius: 20px`, `380px` wide, `blur(22px)`, `--shadow-glass`), preserving all 6 sections with carved `--bg-inset` containers.
8. **Action & Confirmation Dialog (`ActionDialog.svelte` + `ui/Dialog.svelte`)**
   - Frosted glass modal (`border-radius: 20px`, `blur(22px)`, `--shadow-glass`) over blurred `--scrim`.
9. **Settings View (`SettingsView.svelte`)**
   - **Appearance / Theme Switcher removed.** Floating frosted-glass header capsule above 4 spacious card-based sections (**Game Folders**, **Storage**, **Catalog Source**, **About**) using `16px`-radius `--neo-card` containers and carved inset wells.

---

## 7. Desktop Polish, Accessibility & Architecture Guardrails

- **App-like interaction:** `user-select: none` on UI chrome; `user-select: text` on file paths, mod descriptions, error details, and inputs.
- **Full keyboard reachability:** Visible `2px` `--brand` (`#e6fffc`) focus rings (`:focus-visible`), full Tab order, Esc closes drawer/dialogs, `Ctrl+,` opens Settings, `Ctrl+R` refreshes catalog, `/` focuses search.
- **Native feel on Windows:** Custom thin dark scrollbars (`--scrollbar-thumb`); `scrollbar-gutter: stable` on scrollable lists.
- **Zero Svelte store & Go logic changes:**
  - All Svelte stores (`frontend/src/lib/stores/*.svelte.ts`) and Go packages (`internal/**`, `app.go`) remain untouched.
  - `frontend/src/app.css` locks dark mode on `:root` with `color-scheme: dark !important`.
  - `main.go` sets Wails `BackgroundColour` to `&options.RGBA{R: 16, G: 23, B: 26, A: 1}` (`#10171a`).
