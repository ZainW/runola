# The website

`web/` is TanStack Start with StyleX. Tokens are in `web/src/tokens.stylex.ts`, shared
components in `web/src/components/`. The site is read on a phone as often as on a desk: every
page is designed at 390 px first and checked at 320 px.

## Tokens

Styles use the vars. A raw `oklch(…)` or hex in a component is a bug. The exceptions are the
two `theme-color` metas in `routes/__root.tsx` and the `::selection` rule in `app.css`,
neither of which can read a var.

| Group | Names | Notes |
| --- | --- | --- |
| `color` | `chrome`, `paper`, `elevated`, `well` | The page, a card, a floating thing, a recessed box |
| | `text`, `text2`, `text3` | `text2` is for anything meant to be read. `text3` is for rules and marks only |
| | `line`, `lineStrong`, `hover` | Hairlines, a quiet button's edge, a hover fill |
| | `accent`, `accentSoft` | Marks and tints |
| | `accentFill`, `accentFillHover`, `onAccent` | The primary button and the words on it |
| | `green` | Success |
| | `scrim` | Behind something that opens over the page (the header's menu). The app's `shade(0.25)` |
| `chart` | `old`, `nano` | Chart marks only, checked for colour-blind separation beside the clay |
| `font` | `serif`, `sans`, `mono` | Charter for headings and prose, Inter for the interface, Geist Mono for commands |
| `radius` | `window` 12, `card` 9, `control` 6 | A screenshot, a card or command box, a small control. A pill is written `999`, inline code `4` |
| `shadow` | `raised`, `window` | A card; a screenshot of the app |
| `ease` | `out` | Anything that moves or scales. A fade of colour or opacity uses plain `ease` |
| `media` | `hover`, `coarse`, `roomy`, `wide`, `calm` | See below |

```tsx
// Correct (components/ui.tsx)
backgroundColor: { default: color.accentFill, ':hover': { default: null, [media.hover]: color.accentFillHover } },

// Incorrect: a raw colour, and a hover that sticks after a tap on a phone
backgroundColor: { default: 'oklch(0.56 0.134 41.9)', ':hover': 'oklch(0.51 0.128 41.9)' },
```

### Media

- `media.hover`: every `:hover` style goes inside it. A bare `:hover` stays lit after a tap.
- `media.coarse`: a touch pointer. Use it to grow a target to 44 px.
- `media.roomy` (700 px): two columns fit. Below it, one column.
- `media.wide` (1061 px): a chapter has room for its margin note.
- A breakpoint only one component needs is written in place with a comment saying what
  breaks there (`'@media (min-width: 860px)'` in `components/Site.tsx`). Don't add a
  breakpoint for a device; add one where the content stops fitting.
- `media.calm`: reduced motion. Every `scale`, `filter` and movement has a `media.calm`
  value that turns it off; colour and opacity may stay.

## Which component?

```
Is it a link?
 ├── It goes somewhere and is the main thing to do here → ButtonLink (variant "primary")
 ├── It goes somewhere and is a second choice beside one → ButtonLink variant="quiet"
 ├── It is in a sentence → TextLink
 └── It stands by itself under a paragraph → TextLink alone
Is it an action on this page?
 ├── Copying something → CopyButton, or Command when the thing is a shell command
 └── Anything else → Button
```

## ButtonLink and Button

`ButtonLink` navigates (`to` for a page of this site, with `hash` for a place on it; `href`
for anywhere else). `Button`
runs `onClick`. Both are a 44 px pill.

- `variant`: `primary` (the default) or `quiet`. Nothing else exists. **One `primary` per
  screenful.** `Button` is always primary.
- `size`: `md` (the default, 44 px) or `sm` (36 px to the eye, still 44 px to a thumb). `sm`
  is for the header and for a button inside a card or a row.

```tsx
// Correct (routes/download.tsx): a second choice inside a card
<ButtonLink href={asset.url} size="sm" variant="quiet">…</ButtonLink>

// Incorrect: "ghost" doesn't exist, and neither does "lg"
<ButtonLink href={asset.url} size="lg" variant="ghost">…</ButtonLink>
```

## TextLink

Ink-coloured, medium weight, underlined 0.09em thick and 0.2em below the baseline, in
`text2`. The underline turns clay on hover. `alone` gives a link that isn't in a sentence a
44 px target. Don't colour a link with the accent: the underline is what says it is a link.

## Command, CopyButton and Code

- `Command`: a shell command in a box with its Copy button. `variant="quiet"` is the default.
  Use `variant="primary"` for the one command a page exists to give (the install command),
  at most once a page. Below 700 px the button sits under the command, so a long command
  wraps instead of being squeezed. Pass the command as one string; a flag such as `--scope`
  is never split across lines.
- `CopyButton`: copies `text` and says "Copied" or "Couldn’t copy" in place, without changing
  width. `variant` is required. Give `name` when the visible label alone ("Copy") doesn't say
  what is copied.
- `Code`: a word of code in a sentence. `breaks` lets a long path wrap on a phone.

## A page's type and spacing

These styles are private to each route. Copy them from `routes/download.tsx`; don't invent a
new size.

| Piece | Style |
| --- | --- |
| Page title | `font.serif`, `clamp(36px, 5vw, 56px)`, weight 400, line height 1.06, `textWrap: 'balance'` |
| Lede under it | `font.serif`, `clamp(18px, 1.9vw, 21px)`, line height 1.6, `color.text2` |
| Section heading | `font.serif`, `clamp(24px, 2.6vw, 30px)`, weight 400, line height 1.2, `textWrap: 'balance'` |
| Body text | 16 px, line height 1.6, `color.text2`, `textWrap: 'pretty'` |
| A section | `display: 'grid'`, `gap: 16`, `marginTop: 'clamp(56px, 7vw, 80px)'` |
| The text column | `maxWidth: 640` |
| Two actions side by side | `display: 'flex'`, `flexWrap: 'wrap'`, `columnGap: 24`, `rowGap: 14` (`actions` in `routes/index.tsx`) |

Headings are weight 400: Charter carries a title by size, not by boldness.

## Page pieces

- A section of the home page is a `Chapter`. A section of `/download` or `/assistants` is a
  plain `<section>` with the styles above.
- A question that opens to show its answer is a `<details>` with the `data-open-mark` plus
  sign from `app.css`. The one implementation is `Faq` in `routes/assistants.tsx`; move it to
  `components/` before using it on a second page.
- `Chapter`: a section of a long page, with `id`, `title` and an optional `figure`. `layout`
  is `wide` (the default: the figure under the text and wider than it), `text` (under and as
  wide) or `beside`.
- `WindowShot` and `TranscriptShot`: screenshots of the app. They are headless renders, never
  mock-ups, and are regenerated when the app's look changes. Below 700 px a `WindowShot` shows a
  4:5 crop of the wide render, or, for a scene listed in `HAS_NARROW` in `components/Shot.tsx`,
  the app rendered 420 points wide. `AskShot` is the ⌘K palette at its own 640 points; below
  670 px, where that stops fitting, it is the palette rendered in a 344-point window.
- `Terminal` in `components/figures.tsx`: commands and what they print, as text. A typed line
  has a `$` and medium weight, so it isn't told from output by colour alone.
- `SiteHeader`, `SiteFooter`, `SkipLink`: once, in the root route. Below 700 px the header's
  links move into its Menu panel; a new link goes in `SECTIONS` or `PAGES` in
  `components/Site.tsx` so both get it.

## Rules for anything new

- Body text is 16 px (15 px for the reference text on `/assistants`). Nothing a person reads is under 12 px; the one smaller text is
  the chart's axis ticks, in mono at 11 px.
- Every target is 44 px tall to a thumb, even when it looks smaller (see `buttonSmall`).
- Focus is the browser's ring from `app.css` (`2px solid currentColor`, 2 px away). Don't
  remove it, and set `outlineColor` where `currentColor` would vanish, as the primary button
  does.
- A press scales to 0.97; nothing else scales. Transitions are 150 ms and name the
  properties they change. Never `transition: all`.
- A label that changes in place (Copy, Copied) keeps its width: stack the labels in one grid
  cell, as `CopyButton` does.
- Prose is 60 to 75 characters a line at desktop widths.
- The page never scrolls sideways at 320 px. If a table can't fit, the table scrolls inside
  its own box (`tableScroll` in `components/transcribe2.tsx`).
