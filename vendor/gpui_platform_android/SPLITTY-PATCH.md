# Android backend for gpui 0.3.0

Source: `crates/gpui_platform_android` of zed-industries/gpui pull request 861
at `9185cbf29de1957227059cda53aa0348cb004f1f` (Apache-2.0, license retained).
The pull request was open and unreviewed when it was copied. Parts of it are
adapted from gpui-mobile by Balamurali Pandranki under its Apache-2.0 option.

Local changes:

- The `Platform`, `PlatformWindow`, `PlatformDispatcher` and text system
  implementations follow the traits of gpui 0.3.0. Touches carry no
  timestamp there.
- `queue.rs` replaces GPUI's priority queue, which 0.3.0 does not export on
  Android.
- A deletion in a field without text presses Backspace. A terminal takes text
  but shows none of its own, so the soft keyboard's Backspace was lost.
- A field that keeps no text is reported as such, and the keyboard is told only
  its selection after an edit. It was restarted for every character typed into a
  terminal, and characters sent during a restart were lost.
- A field without suggestions has the input type of a visible password. Some
  keyboards ignore `NO_SUGGESTIONS` and compose words.
- Chords with Ctrl, Alt or Meta go past the keyboard app. Some keyboards take
  the chords of a hardware keyboard while their own keys are hidden.
- A hardware key types the character of its own keyboard's layout, and AltGr
  types text.
- The symbol font of the system is loaded too, and the emoji font whatever its
  format is, since the vendored renderer draws COLR version 1. A symbol that the
  requested font lacks comes from the symbol fonts first; otherwise the emoji
  font would supply `✔` or `⏸` in color.
- `fonts/NotoSansSymbols2-Subset.ttf` adds symbols that no Android font has, such
  as `⏵`: the blocks 2300–23FF, 25A0–25FF, 2600–27BF and 2B00–2BFF of "Noto Sans
  Symbols 2" (SIL Open Font License 1.1, `fonts/OFL.txt`), cut out with
  `pyftsubset --no-hinting --drop-tables+=GSUB,GPOS,GDEF`. SHA-256 of the
  original: `c4a0a80f0041ce4be81e2478faad22776d23edb98ae3f0d19bd37044820ecf9d`.
- `on_back` and `enable_back` give the app the Back key and gesture. GPUI 0.3.0
  has the platform's half of a back action, but no window sets it.
- The tests of touch timestamps are gone with the timestamps.

Remove this copy once the GPUI version in use has an Android backend.
