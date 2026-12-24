# Rainstaller — Design System (`DESIGN.md`)

> **Style:** Pure Dark-Mode-Only Frosted Glassmorphism
> **Signature Palette:** Snowberry Monochrome (`#e6fffc`) on Deep Slate-Teal (`#10171a`)
> **Surface Mode:** Operate (calm, luminous desktop mod utility with fluid spring motion)
> **Related Docs:** [PRODUCT.md](PRODUCT.md) · [docs/design.md](docs/design.md)

---

## 1. Visual Philosophy

Rainstaller is a **pure frosted-glass dark-mode desktop instrument** — crisp translucent layers floating over an atmospheric Snowberry mist canvas, with zero neumorphic embossing and fluid spring-like motion:

- **Snowberry Monochrome commitment:** Snowberry White (`#e6fffc`) serves as both primary luminous ink and the sole brand accent (primary CTAs, active toggles, focus rings, glass specular rims, and subtle inner glow on enabled mod cards). Semantic status colors (`success`, `warning`, `danger`) remain the only other chromatic focal points.
- **Layered frosted translucency (no neumorphism):** Depth comes strictly from backdrop blur tiers (`12px` / `18px` / `26px`), hairline `1px` top-edge specular highlights (`rgba(230, 255, 252, 0.10–0.22)`), soft ambient drop shadows, and a multi-lobe Snowberry radial mist canvas underneath so every glass pane visibly refracts tonal variation.
- **Spatial breathing room:** `16px` outer shell gutter, `20px` pane gap, `252px` floating glass sidebar rail (`20px` radius), floating glass header capsule (`18px` radius), spacious 2-column Bento frosted-glass mod cards (`16px` radius), and a centered floating glass modal for mod details (`22px` radius).
- **Flowy, spring-like motion:** Consistent spring cubic-bezier (`cubic-bezier(0.22, 1.12, 0.36, 1)`) and fluid exponential easing (`cubic-bezier(0.16, 1, 0.3, 1)`) power modal entrances, staggered Bento card reveals, hover lifts, filter reflows, view crossfades, and toggle glides — with full `prefers-reduced-motion` support.
- **Dark-mode-only with zero dead theme CSS:** All tokens live directly on `:root` with `color-scheme: dark !important`. No `[data-theme]` selectors, no Appearance switcher in Settings, and no light-mode fallbacks.

---

## 2. Color, Glass & Motion Token System (Dark-Mode-Only)

All text/surface pairings meet or exceed **WCAG 2.1 AA (4.5:1)** for normal text and **3:1** for UI controls. All tokens are declared directly on `:root` in `frontend/src/app.css`.

### 2.1 Canvas & Atmospheric Mist

| Token | Value | Role |
| :--- | :--- | :--- |
| `--bg-canvas` | `#10171a` | Primary workspace canvas (matches Wails `BackgroundColour` in `main.go`) |
| `--bg-canvas-mist` | `radial-gradient(ellipse 66% 52% at 10% 6%, rgba(230, 255, 252, 0.085), transparent 62%), radial-gradient(ellipse 52% 46% at 88% 10%, rgba(94, 234, 212, 0.055), transparent 60%), radial-gradient(ellipse 62% 54% at 76% 102%, rgba(230, 255, 252, 0.065), transparent 62%), radial-gradient(ellipse 46% 42% at 22% 94%, rgba(94, 234, 212, 0.04), transparent 58%)` | Soft multi-lobe Snowberry/teal mist refracted through frosted glass surfaces |

### 2.2 Frosted Glass Surface Tiers

| Token | Value | Role |
| :--- | :--- | :--- |
| `--bg-glass-subtle` | `rgba(230, 255, 252, 0.035)` | Recessed translucent wells: search input, filter capsule, card footer pills, OFF switch track, modal lists |
| `--bg-glass-control` | `rgba(230, 255, 252, 0.065)` | Interactive glass surfaces: secondary buttons, folder chip, active filter thumb, hover pills |
| `--bg-glass-control-hover` | `rgba(230, 255, 252, 0.11)` | Hover tint on interactive glass controls |
| `--bg-glass-card` | `rgba(18, 30, 35, 0.56)` | Bento mod cards and Settings cards (`blur(14px) saturate(130%)`) |
| `--bg-glass-card-hover` | `rgba(24, 39, 45, 0.68)` | Hover surface on Bento glass cards |
| `--bg-glass` | `rgba(16, 27, 32, 0.62)` | Floating `GameHeader` capsule, Settings header capsule, active-transfer pill (`blur(18px)`) |
| `--bg-glass-elevated` | `rgba(15, 26, 31, 0.80)` | Floating `Sidebar` rail, centered `ModDrawer` modal, `ActionDialog` modal, `Tooltip` (`blur(26px)`) |
| `--glass-blur-sm` | `14px` | Backdrop blur for Bento cards, Settings cards, and controls |
| `--glass-blur` | `18px` | Backdrop blur for floating header capsules & tooltips |
| `--glass-blur-heavy` | `26px` | Backdrop blur for floating sidebar rail and centered glass modals |
| `--glass-rim` | `rgba(230, 255, 252, 0.14)` | Crisp luminous outer glass perimeter border |

### 2.3 Snowberry White Ink & Primary Accent

| Token | Value | Role / Contrast |
| :--- | :--- | :--- |
| `--brand` | **`#e6fffc`** | **Snowberry White** — primary CTA fill, active switch ON track, progress fill, focus rings, active highlights |
| `--brand-hover` | `#f4fffe` | Primary button hover peak |
| `--brand-foreground` | `#071918` | Ink/icons on `--brand` fills (**17.3:1** WCAG AAA) |
| `--brand-soft` | `rgba(230, 255, 252, 0.09)` | Selected tint, brand badges, subtle Snowberry washes |
| `--brand-soft-hover` | `rgba(230, 255, 252, 0.15)` | Text selection highlight, hover on Snowberry washes |
| `--brand-glow` | `rgba(230, 255, 252, 0.22)` | Soft ambient luminous glow on ON switch, active dot, and primary CTA hover |
| `--text-primary` | `#e6fffc` | Headings, mod titles, primary labels (**16.6:1** on `#10171a`) |
| `--text-secondary` | `#9ab5b8` | Summaries, descriptions, helper copy (**8.5:1** on `#10171a`) |
| `--text-muted` | `#7b989c` | Author names, metadata, versions, sizes, section headers (**5.0:1+** on card/glass layers) |

### 2.4 Glass Borders, Ambient Elevation & Motion Curves

| Token | Value | Role |
| :--- | :--- | :--- |
| `--border` | `rgba(230, 255, 252, 0.08)` | Hairline translucent structural & card borders |
| `--border-strong` | `rgba(230, 255, 252, 0.16)` | Interactive hover borders, active tabs, focused edges |
| `--shadow-glass-sm` | `0 6px 18px -6px rgba(2, 6, 8, 0.46), inset 0 1px 0 rgba(230, 255, 252, 0.10)` | Active sidebar pill, active filter tab, glass buttons, folder chip |
| `--shadow-glass-card` | `0 10px 28px -10px rgba(2, 6, 8, 0.56), inset 0 1px 0 rgba(230, 255, 252, 0.11)` | Resting Bento glass cards and Settings cards |
| `--shadow-glass-card-hover` | `0 18px 40px -10px rgba(2, 6, 8, 0.68), 0 0 0 1px rgba(230, 255, 252, 0.14), inset 0 1px 0 rgba(230, 255, 252, 0.17)` | Hovered Bento glass card (`translateY(-3px) scale(1.006)`) |
| `--shadow-glass-card-enabled` | `0 12px 30px -10px rgba(2, 6, 8, 0.58), inset 0 1px 0 rgba(230, 255, 252, 0.22), inset 0 0 26px rgba(230, 255, 252, 0.06)` | Enabled mod cards — subtle Snowberry White inner glow |
| `--shadow-glass-card-selected` | `0 18px 40px -10px rgba(2, 6, 8, 0.70), 0 0 0 1px rgba(230, 255, 252, 0.30), inset 0 1px 0 rgba(230, 255, 252, 0.24), inset 0 0 30px rgba(230, 255, 252, 0.085)` | Card currently inspected in modal |
| `--shadow-glass-modal` | `0 28px 72px -12px rgba(2, 6, 8, 0.78), 0 8px 24px rgba(2, 6, 8, 0.48), inset 0 1px 0 rgba(230, 255, 252, 0.16)` | Floating sidebar rail, header capsule, centered mod details modal, `ActionDialog` |
| `--shadow-tooltip` | `0 10px 26px -6px rgba(2, 6, 8, 0.65), inset 0 1px 0 rgba(230, 255, 252, 0.14)` | Floating `Tooltip` popover |
| `--scrim` | `rgba(4, 9, 12, 0.62)` | Dimmed backdrop overlay behind modals (`blur(8px)`) |
| `--ease-spring` | `cubic-bezier(0.22, 1.12, 0.36, 1)` | Spring-like micro-overshoot for hover lifts, modal pops, switch glides, active tabs |
| `--ease-fluid` | `cubic-bezier(0.16, 1, 0.3, 1)` | Smooth exponential deceleration for fades, glow blooms, and transitions |

### 2.5 Semantic Status & Control Tokens

| Token | Value | Role |
| :--- | :--- | :--- |
| `--success` / `--success-soft` | `#4ade80` / `rgba(74, 222, 128, 0.12)` | Verified folder, enabled status, remote catalog |
| `--warning` / `--warning-soft` | `#fbbf24` / `rgba(251, 191, 36, 0.12)` | Update available, drifted files, offline cache notice |
| `--danger` / `--danger-soft` | `#fb7185` / `rgba(251, 113, 133, 0.12)` | Errors, file conflicts, destructive badges & alerts |
| `--danger-foreground` | `#28060c` | Ink on solid `--danger` buttons (**7.1:1** WCAG AAA) |
| `--switch-thumb-off` | `#c7e0de` | Translucent frost thumb when switch is OFF |
| `--switch-thumb-on` | `#071918` | Crisp obsidian thumb when switch is ON (on `--brand`) |
| `--scrollbar-thumb` | `rgba(230, 255, 252, 0.14)` | Custom thin dark scrollbar thumb |
| `--scrollbar-thumb-hover` | `rgba(230, 255, 252, 0.28)` | Scrollbar thumb hover |

---

## 3. Typography

Bundled offline via `@fontsource-variable/geist` and `@fontsource-variable/geist-mono` for deterministic rendering on every Windows machine.

| Scale | Font | Size / Line Height | Weight | Tracking | Usage |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Page Title** | Geist | `22px` / `28px` | `600` | `-0.025em` | Game title, Settings title |
| **Modal Title** | Geist | `18px` / `25px` | `600` | `-0.02em` | Mod name in centered detail modal |
| **Card Title** | Geist | `15px` / `21px` | `600` | `-0.01em` | Mod title on Bento cards |
| **Section Label** | Geist | `11px` / `16px` | `600` | `+0.06em` | Uppercase section headers (`GAMES`, `VAULT`) |
| **Body / Nav Title** | Geist | `14px` / `20px` | `500` | `-0.005em` | Sidebar navigation items, folder names |
| **Body Secondary** | Geist | `13px` / `20px` | `400` | `0` | Mod card 2-line summaries, descriptions, helper copy |
| **Meta / Mono** | Geist Mono | `12px` / `16px` | `400` | `0` | Version pills (`v1.2.0`), paths, sizes, SHA-256, `tabular-nums` |

- All dynamic numbers (percentages, MB/s, ETA, mod/update counts) MUST use `font-variant-numeric: tabular-nums`.

---

## 4. Layout, Spacing & Glass Surface Map

### 4.1 Window Geometry & Breathing Room
- **Window Title:** `Rainstaller`
- **Default / Minimum:** `1080 × 720` (resizable) / `880 × 600` minimum
- **Outer Shell Frame:** `padding: 16px`, `gap: 20px` between floating sidebar rail and right workspace
- **Floating Sidebar Rail:** `252px` fixed width, `border-radius: 20px`, `8px` vertical gaps between `42px` game pills
- **Floating Header Capsule:** `min-height: 68px`, `border-radius: 18px`, `padding: 12px 20px`
- **Bento Mod Grid:** `grid-template-columns: repeat(auto-fill, minmax(320px, 1fr))`, `gap: 16px`, scroll container padded (`6px 8px 24px 4px`) so hover lifts and ambient shadows never clip (2 columns at `1080px`, collapsing cleanly to 1 column near `880px`)
- **Centered Mod Details Modal (`ModDrawer.svelte`):** `width: min(560px, calc(100vw - 48px))`, `max-height: min(760px, calc(100vh - 56px))`, centered over blurred dimmed backdrop (`border-radius: 22px`)
- **Radii:** `10px` inputs/buttons/chips, `12px` nav pills/banners, `16px` Bento & Settings cards, `18px` header capsules, `20px` floating sidebar & `ActionDialog`, `22px` centered mod details modal, `9999px` toggles/badges/status dots

### 4.2 Glass Layer Map

| Surface / Component | Glass Tier | Visual Recipe |
| :--- | :--- | :--- |
| App Shell (`.rs-shell`) | Atmospheric Canvas | `--bg-canvas` + `--bg-canvas-mist`, `padding: 16px`, `gap: 20px` |
| `Sidebar` | Heavy Frosted Rail | `252px`, `20px` radius, `--bg-glass-elevated`, `blur(26px) saturate(145%)`, `--glass-rim`, `--shadow-glass-modal`; active game pill uses `--bg-glass-control-hover` + `--border-strong` + `--shadow-glass-sm` |
| `GameHeader` & Settings Header | Frosted Capsule | `18px` radius, `--bg-glass`, `blur(18px) saturate(135%)`, `--glass-rim`, `--shadow-glass-modal`; folder chip uses `--bg-glass-control` + `--border` |
| `ModToolbar` | Translucent Controls | Open & borderless; segmented track uses `--bg-glass-subtle` + `blur(14px)` + `--border`; active tab uses `--bg-glass-control-hover` + `--border-strong` + `--shadow-glass-sm`; search input uses `--bg-glass-subtle` + `blur(14px)` |
| `ModRow` (Bento Card) | Frosted Glass Card | `16px` radius, `min-height: 158px`, `--bg-glass-card`, `blur(14px) saturate(130%)`, `--border`, `--shadow-glass-card`; enabled mods gain subtle Snowberry inner glow (`--shadow-glass-card-enabled`); hover floats up `-3px scale(1.006)` (`--shadow-glass-card-hover`); footer bar uses `--bg-glass-subtle` |
| `ModDrawer` (Details Modal) | Centered Floating Glass Modal | Centered flex overlay, `min(560px, calc(100vw - 48px))`, `22px` radius, `--bg-glass-elevated`, `blur(26px) saturate(145%)`, `--glass-rim`, `--shadow-glass-modal`, dimmed `blur(8px)` backdrop |
| `ActionDialog` / `ui/Dialog` | Centered Glass Confirm Modal | `20px` radius, `--bg-glass-elevated`, `blur(26px) saturate(145%)`, `--glass-rim`, `--shadow-glass-modal`, dimmed `blur(8px)` backdrop |
| `ui/Tooltip` | Frosted Popover | `--bg-glass-elevated`, `blur(18px)`, `--glass-rim`, `--shadow-tooltip` |
| `SettingsView` | Glass Header + Glass Cards | **No Appearance section.** Floating glass header capsule + `16px`-radius `--bg-glass-card` cards (`--shadow-glass-card`) and `--bg-glass-subtle` path/progress wells |

---

## 5. Flowy Spring Motion Choreography

Built with **Svelte 5 native transitions** + CSS spring timing functions — zero extra animation packages.

| Interaction | Transition | Timing |
| :--- | :--- | :--- |
| **Centered Mod Details Modal** | Custom spring pop (`scale(0.94) translateY(14px)` → `1 / 0`, `backOut`-like smooth overshoot) + `fade` on blurred backdrop | `280ms` in / `180ms` out |
| **Confirm / Conflict Dialog** | Spring pop (`scale(0.94) translateY(10px)` → `1 / 0`) + `fade` backdrop | `240ms` in / `160ms` out |
| **Bento Card Staggered Entrance** | CSS `@keyframes rs-card-enter` (`translateY(10px) scale(0.985)` → `0 / 1`, `var(--ease-spring)`) with `min(index * 28ms, 220ms)` stagger on game switch | `320ms` |
| **Bento Card Hover Lift** | CSS `transform: translateY(-3px) scale(1.006)`, `box-shadow`, `border-color`, `background-color` (`var(--ease-spring)`) | `260ms` |
| **Bento Grid Filter Reflow** | `animate:flip={{ duration: 280, easing: quintOut }}` (lists ≤ 60 cards) | `280ms` |
| **View & Game Crossfade** | `fly={{ y: 8, duration: 220, easing: quintOut }}` | `220ms` |
| **Toggle Switch Thumb** | CSS `transform 260ms var(--ease-spring)` + elastic active stretch + Snowberry glow bloom | `260ms` |
| **Inline Progress Bar Reveal** | `slide={{ duration: 200, easing: quintOut }}` + smooth width transition | `200ms` |
| **Glass Buttons & Nav Pills** | `var(--ease-spring)` hover lift and `scale(0.97)` active press | `200ms` |

### Reduced Motion
When `@media (prefers-reduced-motion: reduce)` is active, all fly/flip/scale/stagger animations disable (`0ms`), hover transforms are neutralized, and CSS transitions clamp to `60ms`.

---

## 6. Component Specifications (`bits-ui` + Tailwind v4)

1. **Bento Glass Mod Card (`ModRow.svelte`)**
   - Translucent frosted card (`16px` radius, `min-height: 158px`, `--bg-glass-card`, `blur(14px)`).
   - **3-Zone Anatomy:** Header (title + chevron) & wrapping badge rail → 2-line clamped summary → translucent footer bar (version/size glass pill + author on left; secondary actions + `44×24px` `Switch` or Snowberry `Install` CTA on right).
   - **Enabled State:** Subtle Snowberry White inner glow (`--shadow-glass-card-enabled`) + soft top-right frost tint + crisp `rgba(230, 255, 252, 0.20)` rim.
   - **Progress:** `3px` Snowberry progress bar flush along card bottom edge.
2. **Centered Mod Details Modal (`ModDrawer.svelte`)**
   - Centered floating glass modal (`min(560px, calc(100vw - 48px))`, `22px` radius) over dimmed `blur(8px)` backdrop.
   - Manages focus into the modal on open and restores prior focus on close; `Escape` and backdrop click dismiss cleanly.
   - Preserves all 6 sections (Header, Primary Action Bar, About, Clickable Dependencies, Collapsible Deployed Files, Danger Zone) using `--bg-glass-subtle` list cards.
3. **Toggle Switch (`ui/Switch.svelte` via `bits-ui`)**
   - `44×24px` frosted track (`--bg-glass-subtle` + `--border` when OFF; `--brand` + `--brand-glow` when ON) with fluid spring-sliding `18×18px` thumb.
4. **Buttons (`ui/Button.svelte`)**
   - `primary`: solid Snowberry White (`#e6fffc`) with `#071918` ink + ambient hover glow; `secondary`: frosted `--bg-glass-control` + `--border` + `--shadow-glass-sm`; `ghost`: transparent resting → `--bg-glass-control` on hover; `danger`: solid `--danger` (`#fb7185`) with `#28060c` ink.
5. **Inputs (`ui/Input.svelte`)**
   - Translucent frosted well (`--bg-glass-subtle`, `blur(14px)`, `1px solid var(--border)`, `10px` radius), luminous `--brand` ring on focus.
6. **Floating Frosted Sidebar (`Sidebar.svelte`)** & **Header Capsule (`GameHeader.svelte`)**
   - Floating `252px` glass rail (`20px` radius) and `18px`-radius header capsule framing an open borderless `ModToolbar`.
7. **Settings View (`SettingsView.svelte`)**
   - **Appearance switcher removed.** Floating glass header capsule above 4 glass-card sections (**Game Folders**, **Storage**, **Catalog Source**, **About**).

---

## 7. Desktop Polish, Accessibility & Architecture Guardrails

- **App-like interaction:** `user-select: none` on UI chrome; `user-select: text` on file paths, mod descriptions, error details, and inputs.
- **Full keyboard reachability:** Visible `2px` `--brand` (`#e6fffc`) focus rings (`:focus-visible`), full Tab order, Esc closes confirm dialog first then mod details modal, `Ctrl+,` opens Settings, `Ctrl+R` refreshes catalog, `/` focuses search.
- **Zero Svelte store & Go logic changes:**
  - All Svelte stores (`frontend/src/lib/stores/*.svelte.ts`) and Go packages (`internal/**`, `app.go`) remain untouched.
  - `frontend/src/app.css` locks dark mode on `:root` with `color-scheme: dark !important`.
  - `main.go` sets Wails `BackgroundColour` to `&options.RGBA{R: 16, G: 23, B: 26, A: 1}` (`#10171a`).
