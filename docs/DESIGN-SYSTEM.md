# Notch design system

All UI is Slint (`ui/*.slint`). The scales and component anatomy come from [Astryx](https://astryx.atmeta.com), ported to native Slint: there is no web view. The rail and its bubbles follow [codenotch](https://github.com/vinzdg/codenotch).

Pages never hard-code a spacing, radius, font size, alpha, easing or duration: they use the tokens below and the shared components. Raw hex only exists in the theme palettes (`src/appearance.rs`), the theme materials (`ui/skin.slint`), the rail colours (`ui/rail.slint`) and the theme previews (`Themes` in `ui/setup.slint`).

## Tokens (`Tokens` in `ui/globals.slint`)

| Group | Tokens |
| --- | --- |
| Spacing | `s1` 4, `s2` 8, `s3` 12, `s4` 16, `s6` 24 |
| Radius | `r-sm` 4, `r-md` 8 (controls), `r-lg` / `r-xl` 12 (cards), `r-2xl` 16; scaled by the theme (`Theme.radius-k`); a panel uses `Theme.corner` |
| Type | 12 (`fs-micro`, `fs-caption`), 14 (`fs-label`, `fs-body`, `fs-lead`), 20 (`fs-title`, `fs-stat`), 28 (`fs-display`) |
| Hit target | `hit-md` 32, `hit-lg` 40 |
| Alpha steps (`Theme.text.with-alpha(..)`) | `a-wash` .06, `a-fill` .1 (control fill, 1px outline), `a-strong` .18 (hover, tracks), `a-disabled` .5 (opacity) |
| Easing | `ease` = cubic-bezier(0.24, 1, 0.4, 1) for everything that moves |

A size outside the type scale is only for one large figure per page (the timer).

## Motion (`Motion` in `ui/widgets.slint`)

`fast` 120 ms (hover), `base` 175 ms (toggles, state), `slow` 280 ms (panels), `slower` 410 ms (bars), `enter` (page entrance). All are 0 with reduced motion and in the Windows 95 theme. Hover and press change colour only: nothing scales or lifts.

## Colour

`Theme` is set per theme by `src/appearance.rs`: `island-bg`, `text`, `dim`, `faint`, `tile`, `tile-border`, `accent`, `on-accent`, `accent-text`, and the status colours `green`, `amber`, `pink`.

- The accent marks the one primary button of a screen, and switches that are on.
- Selection is neutral (a fill or an ink outline), not accent.
- Status colours only carry meaning. On the rail, usage is green, yellow from 60 %, red from 85 %.

The rail and its bubbles are black in every theme unless "Use the theme's colours" is on.

## Themes

Ten, each with a light and a dark version: Notch (Astryx), Windows 95, XP, Vista, 7, 8, 10, 11, iOS 26 and iOS 6. A theme changes materials (`Skin`), never layout.

## Components

`ui/widgets.slint`: `Button` (primary / default / ghost), `IconButton`, `IconGlyph`, `Chip`, `Segmented`, `Switch`, `Slider`, `Tile`, `Enter`.
`ui/widgets2.slint`: `Card`, `MTile`, `ToolTile`, `StateTile`, `StatTile`, `StatBar`, `LabeledSlider`, `TextField`, `HexField`, `SectionTitle`, `FieldLabel`, `TextLink`, `Swatch`.
`ui/setup.slint`: `EdgePicker`, `ItemRow`, `ThemeGrid`, shared by Settings and the welcome tour.
`ui/rail.slint`: `Ring`, `RailView`, `GlanceView`. `ui/toast.slint`: `ToastView`.
