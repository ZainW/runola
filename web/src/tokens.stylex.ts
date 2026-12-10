import * as stylex from '@stylexjs/stylex'

// Runola's palette, from crates/runola/src/ui/theme.rs, in OKLCH. The same paper, ink and
// clay as the app, so a screenshot sits on the page without a seam.
export const color = stylex.defineVars({
  chrome: { default: 'oklch(0.958 0.008 91.5)', '@media (prefers-color-scheme: dark)': 'oklch(0.187 0 0)' },
  paper: { default: 'oklch(0.991 0.004 91.4)', '@media (prefers-color-scheme: dark)': 'oklch(0.222 0 0)' },
  elevated: { default: 'oklch(1 0 0)', '@media (prefers-color-scheme: dark)': 'oklch(0.26 0 0)' },
  well: { default: 'oklch(0.964 0.008 91.5)', '@media (prefers-color-scheme: dark)': 'oklch(0.2 0 0)' },
  text: { default: 'oklch(0.228 0.006 78.2)', '@media (prefers-color-scheme: dark)': 'oklch(0.943 0 0)' },
  // Passes 4.5:1 on chrome and paper; use it for anything meant to be read.
  text2: { default: 'oklch(0.512 0.014 79.7)', '@media (prefers-color-scheme: dark)': 'oklch(0.715 0 0)' },
  // Too light for body text. Rules, tree lines and other marks only.
  text3: { default: 'oklch(0.684 0.016 84.6)', '@media (prefers-color-scheme: dark)': 'oklch(0.538 0 0)' },
  line: { default: 'oklch(0.31 0.033 66.1 / 0.1)', '@media (prefers-color-scheme: dark)': 'oklch(1 0 0 / 0.08)' },
  lineStrong: { default: 'oklch(0.31 0.033 66.1 / 0.16)', '@media (prefers-color-scheme: dark)': 'oklch(1 0 0 / 0.14)' },
  hover: { default: 'oklch(0.31 0.033 66.1 / 0.05)', '@media (prefers-color-scheme: dark)': 'oklch(1 0 0 / 0.05)' },
  accent: { default: 'oklch(0.577 0.134 41.9)', '@media (prefers-color-scheme: dark)': 'oklch(0.716 0.117 43.2)' },
  // The app's clay, a hair darker in light mode so paper-coloured text on it reaches 4.5:1.
  accentFill: { default: 'oklch(0.56 0.134 41.9)', '@media (prefers-color-scheme: dark)': 'oklch(0.716 0.117 43.2)' },
  accentFillHover: { default: 'oklch(0.51 0.128 41.9)', '@media (prefers-color-scheme: dark)': 'oklch(0.77 0.105 43.2)' },
  accentSoft: { default: 'oklch(0.577 0.134 41.9 / 0.12)', '@media (prefers-color-scheme: dark)': 'oklch(0.716 0.117 43.2 / 0.16)' },
  onAccent: { default: 'oklch(0.991 0.004 91.4)', '@media (prefers-color-scheme: dark)': 'oklch(0.222 0 0)' },
  green: { default: 'oklch(0.535 0.098 149.9)', '@media (prefers-color-scheme: dark)': 'oklch(0.758 0.108 151)' },
  // The app's sheet scrim, shade(0.25) in ui/theme.rs: black at a quarter, in both themes.
  scrim: 'oklch(0 0 0 / 0.25)',
})

// Marks in the 0.4.0 error chart beside the clay: the removed model in grey, Nano in ink. Checked with the
// dataviz palette validator against paper in both themes: with the clay, every pair stays apart under
// protanopia and deuteranopia (ΔE ≥ 11), and every mark reaches 3:1.
export const chart = stylex.defineVars({
  old: { default: 'oklch(0.635 0.014 84.6)', '@media (prefers-color-scheme: dark)': 'oklch(0.61 0 0)' },
  nano: { default: 'oklch(0.36 0.01 78.2)', '@media (prefers-color-scheme: dark)': 'oklch(0.9 0 0)' },
})

// The breakpoints are where the content breaks: 700px is where two columns fit side by side,
// 1061px is where a chapter has room for its margin note.
export const media = stylex.defineConsts({
  hover: '@media (hover: hover) and (pointer: fine)',
  coarse: '@media (pointer: coarse)',
  roomy: '@media (min-width: 700px)',
  wide: '@media (min-width: 1061px)',
  calm: '@media (prefers-reduced-motion: reduce)',
})

export const font = stylex.defineVars({
  serif: "Charter, 'Bitstream Charter', 'Sitka Text', Cambria, Georgia, serif",
  sans: "Inter, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif",
  mono: "'Geist Mono', ui-monospace, 'SF Mono', Menlo, monospace",
})

// Depth comes from stacked translucent shadows in light mode and a single ring in dark,
// where a shadow can't be seen.
export const shadow = stylex.defineVars({
  raised: {
    default:
      '0 0 0 1px oklch(0.31 0.033 66.1 / 0.08), 0 1px 2px oklch(0.31 0.033 66.1 / 0.05), 0 6px 16px -6px oklch(0.31 0.033 66.1 / 0.1)',
    '@media (prefers-color-scheme: dark)': '0 0 0 1px oklch(1 0 0 / 0.09)',
  },
  window: {
    default:
      '0 0 0 1px oklch(0.31 0.033 66.1 / 0.1), 0 2px 4px oklch(0.31 0.033 66.1 / 0.04), 0 12px 28px -8px oklch(0.31 0.033 66.1 / 0.14), 0 40px 80px -24px oklch(0.31 0.033 66.1 / 0.18)',
    '@media (prefers-color-scheme: dark)': '0 0 0 1px oklch(1 0 0 / 0.1)',
  },
})

export const radius = stylex.defineVars({
  window: '12px',
  card: '9px',
  control: '6px',
})

export const ease = stylex.defineVars({
  out: 'cubic-bezier(0.23, 1, 0.32, 1)',
})
