# Translating the desktop app

The desktop app has English and German catalogs. German covers every `Text` key,
including update, privacy, Onshape, Fusion export, diagnosis, and reporting dialogs.
The conversion page uses the catalogs for its controls, file dialogs, headings,
buttons, and tooltips. Product and format names remain unchanged. Numeric values
use decimal commas in German; file names, paths, URLs, and version strings do not.
Choose German with `DUTCHMAN_LANGUAGE=de` (or `de-DE`).

Messages supplied by the converter, operating system, external programs, and report
service retain their supplied language. The Discord bot message also stays English
because it is input to the bot. Translating a surrounding explanation does not
rewrite these values.

`python3 scripts/check-german-ui.py` walks the GUI Rust source for literal widget
text, including nested labels, tooltips, dialog titles, and formatted labels. The
script checks that catalog lookups have an English entry and that every English
entry has a current, nonempty German translation. Its unit tests run with the CI
script tests. Each migrated widget must reference its `Text` variant directly;
reverse lookups by English text are rejected. Variant names describe the control,
while existing catalog ids remain stable. Rust catalog tests additionally walk
every `Text` key and verify placeholder names. Historical fallback tests use a
synthetic, test-only locale with every entry pending; German UI tests exercise
the real translated catalog. Add new widget text to the catalogs rather than leaving it as
a literal. Short labels and wrapping explanations help the 1280×800 window fit.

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
2. Add the id and its English to `en.json`, and its German translation to `de.json`. German entries must not remain pending.
3. Give each place its own id, even where the English is the same today: a heading and a
   dialog title that both read "Check a folder" may need different words in another
   language.
4. When you reword an existing string, change it in `en.json` and in each pending file that
   lists it. A language that had translated it now fails the tests until the entry moves back
   to its pending file or is translated again.

## Placeholders

A string with values in it names each one in braces, such as
`"Checked {done} of {total} designs"`. List the names after the id in `texts!`
(`DoctorProgress => "doctor.progress" [done, total],`) and fill them in with
`i18n::format(locale, Text::…, &[("done", …), ("total", …)])`. Values are text: format
numbers in the code before passing them.

A translation keeps every placeholder of its English, spelled the same, and may put them in
any order. Placeholders are filled in once: a value that contains braces is shown as it is.

## Translating

Move an id from `<tag>.pending.json` to `<tag>.json`, with the English as `source` and your
translation as `text`. Translations come from people who speak the language; please don't
submit machine translation unreviewed.

## Checks

`cargo test -p dutchman-gui --locked` checks that every id in the code has English and that the
English catalog has no other ids, that each language covers every id once, that no translation
was made from older English, that every string has exactly the placeholders the code fills in,
that each translation keeps its English's placeholders, and that no text is empty.

The circuit board model-folder controls and source messages accept an explicit
`DUTCHMAN_LANGUAGE=de` (or `de-DE`) override; `LANG` does not select these messages.
Other windows retain their current language handling. The screenshot test sets
this override in an isolated child process.

The drop zone’s “Circuit boards: {programs}” line and its list conjunction use the catalogs.
Program names come from the Electronics module and are not translated.

The Sync explanation, conversion offer, and About link have German catalog entries.
`sync_explanation_screenshots` and `sync_conversion_offer_screenshots` render these views
in English and German, in day and night themes at 1280×800. These ignored UI tests run in
the GUI screenshots workflow with `test-support` enabled.

The CI integration test `sync_window_german_screenshots` renders the Sync first screen
at 1280×800 in English and German, in Day and Night themes, and checks every accessible
label stays inside the window. Its `sync-window-german-first-screen-{en,de}-{Day,Night}.png`
images and `sync-window-german-first-screen-en-de-{Day,Night}.png` comparisons use a distinct
prefix from the Sync explanation screenshots. `sync-window-german-validation-de-{Day,Night}.png`
shows the German message after Start is pressed without choosing a folder. These renders
run in the screenshot workflow's `--test ui` target; the Sync unit tests remain in place.

The conversion header, source rows, theme choices, footer, memory and time estimates,
project counts, and reader capability descriptions use catalog entries. Estimates
format numeric fields before inserting them, so German decimal commas do not alter
file names or paths. CLI estimate and capability output stays in English.

The update controller and Privacy panel select the explicit app language at
creation, including the Settings update rows and source-build explanation.
UI automation attaches stable control keys to widget responses in test-support
and debug builds. These keys preserve the widget's egui ID, visible text, and
existing help; released apps omit the automation metadata. Screenshot queries
use those keys instead of the displayed translations. The estimate wait helper
checks app state rather than searching for an English sentence.

`screenshots` and `app_layout_screenshots` render isolated English and German
child processes. English images keep their existing paths; the German images
go under `de/`. `settings_updates_screenshots` explicitly sets
`DUTCHMAN_LANGUAGE` for its existing `en-US` and `de-DE` image sets.

Combo labels and popup controls have separate automation keys: `positions.control`
and `orientation.control` open the menus, and `positions.*` and `orientation.*`
identify their choices. Batch Open assertions scope their query to `batch.open`
and inspect a matching row, since multiple successful files can offer the same
action. Screenshot readiness checks use app state rather than English summaries.
The unfinished-run screenshot explicitly previews its synthetic log in the isolated
test app rather than relying on the user's default diagnostics folder.
