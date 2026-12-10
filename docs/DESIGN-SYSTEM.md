# Notch design system

All UI is Slint (`ui/*.slint`). Pages never hard-code a spacing, radius, font size, alpha, easing or duration: they use the tokens below and the shared components. Raw hex only exists in the theme palettes (`src/appearance.rs`) and the theme-card previews (`ThemeCard` inputs in `appearance.slint` / `onboarding.slint`).

## Tokens (`Tokens` in `ui/globals.slint`)

| Group | Tokens |
| --- | --- |
| Spacing | `s1` 4, `s2` 8, `s3` 12, `s4` 16, `s6` 24 |
| Radius (outer = inner + padding) | `r-sm` 4, `r-md` 6, `r-lg` 8, `r-xl` 12, `r-2xl` 16; the island uses `Theme.corner` |
| Type | `fs-micro` 11, `fs-caption` 12, `fs-label` 13, `fs-body` 14, `fs-lead` 16, `fs-title` 20, `fs-stat` 22, `fs-display` 28 |
| Hit target | `hit-md` 32, `hit-lg` 40 |
| Alpha steps (`Theme.text.with-alpha(..)`) | `a-wash` .08 (quiet fill), `a-fill` .12 (control fill, 1px outline), `a-strong` .2 (hover, tracks), `a-disabled` .4 (opacity) |
| Press | `press-scale` 0.96 |
| Easing | `ease` = cubic-bezier(0.23, 1, 0.32, 1) (ease-out) for everything that moves |

## Motion (`Motion` in `ui/widgets.slint`)

`fast` 120 ms (hover, press), `base` 180 ms (toggles, state), `slow` 260 ms (reveal, layout), `slower` 400 ms (bars, progress), `enter` (page entrance). All are 0 for reduced motion or the None animation style. Island open/close uses `Appearance.open-ms / close-ms`.

## Colour (`Theme`, set per theme by `src/appearance.rs`)

`island-bg`, `text`, `dim` (.72, .78 on light), `faint` (.5, .6 on light), `tile`, `tile-border`, `accent`, `on-accent`, `accent-text` (accent as text; darkened on light themes), `green`, `amber`, `pink` (status colours; darkened on light themes). Fonts: `font-family`, `font-light`.

## Components

`ui/widgets.slint`: `Button` (primary / danger / glyph), `IconButton` (square or `circle`, path / glyph / children), `IconGlyph`, `Chip`, `Segmented`, `Switch`, `Slider`, `Tile` (pressable, entrance), `Enter`, `Press`.
`ui/widgets2.slint`: `Card`, `MTile` / `ToggleChip` (selectable tiles), `ToolTile`, `StateTile`, `StatTile`, `StatBar` (the one bar; honours the 3 stat styles), `LabeledSlider`, `TextField`, `HexField`, `SectionTitle`, `FieldLabel`, `TextLink`, `ThemeCard`, `Swatch`, `MiniIsland`.

Rules: press scale 0.96 on every pressable; 1px outlines at `a-fill` or lower; disabled = `a-disabled` opacity; hit areas are the visible shape; no `transition: all` equivalents (animate named properties only).
