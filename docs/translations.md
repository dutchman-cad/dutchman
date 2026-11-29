# Translating the desktop app

The desktop app's text moves into catalogs one window at a time. The diagnosis window
(**Diagnose this file**) is the first; the rest of the app is still written in its code.

## The files

All catalogs are in `crates/dutchman-gui/locales/`:

- `en.json` is the source: each string's stable id and its English.
- `<tag>.json` holds one language's translations. Each entry keeps the English it was made
  from, so a later change to the English is caught:

  ```json
  {
    "diagnose.close": { "source": "Close", "text": "…" }
  }
  ```

- `<tag>.pending.json` lists the ids still waiting for a translation, with their current
  English.

Every English id is in exactly one of a language's two files. The app shows English for a
pending id and for a translation whose `source` no longer matches the English, so a reworded
string never shows an out-of-date translation.

## Adding or changing an English string

1. Add the id to `texts!` in `crates/dutchman-gui/src/i18n.rs` and draw it with
   `i18n::text(locale, Text::…)`.
2. Add the id and its English to `en.json`, and to every `<tag>.pending.json`.
3. When you reword an existing string, change it in `en.json` and in each pending file that
   lists it. A language that had translated it now fails the tests until the entry moves back
   to its pending file or is translated again.

## Translating

Move an id from `<tag>.pending.json` to `<tag>.json`, with the English as `source` and your
translation as `text`. Translations come from people who speak the language; please don't
submit machine translation unreviewed.

## Checks

`cargo test -p dutchman-gui --locked` checks that every id in the code has English and that the
English catalog has no other ids, that each language covers every id once, that no translation
was made from older English, and that no text is empty.
