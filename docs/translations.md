# Translating the desktop app

The desktop app has English and German catalogs, and first drafts in French, Spanish, Brazilian
Portuguese, and Simplified Chinese that await review by native speakers (see
[Draft languages](#draft-languages)). German covers every
`Text` key, including update, privacy, Onshape, Fusion export, diagnosis, and reporting dialogs.
The conversion page uses the catalogs for its controls, file dialogs, headings,
buttons, and tooltips. Product and format names remain unchanged. Numeric values
use decimal commas in German, French, Spanish, and Portuguese; file names, paths, URLs, and version
strings do not.

## The web converter

`dutchman-web` offers the same six languages, chosen by the browser or on the page, not by
`DUTCHMAN_LANGUAGE` ([Dutchman Web](web.md#languages)). It builds in the app's catalogs for the
words the two share, and keeps the words only its pages have in
`crates/dutchman-web/locales/`, in the same form as the app's: `en.json` is the source, and each
other language's entry keeps the English it was made from. All five translations there are
drafts. A new or reworded page text needs all five, which `cargo test -p dutchman-web` checks,
as it checks that each app catalog entry the pages use is translated and current. The pages
recognize the converter's sentences by their English, as the app does.

## Choosing a language

Set `DUTCHMAN_LANGUAGE` to `de`, `fr`, `es`, `pt-BR`, or `zh-CN`. A region after it, as in `de-AT`,
`fr-CA`, or `es-MX`, selects the same language, as does a POSIX form such as `pt_BR.UTF-8` or `de.UTF-8`.
`pt` and `pt-PT` also select Brazilian Portuguese, the only Portuguese catalog.
`zh`, `zh-Hans`, `zh-SG`, and `zh_CN.UTF-8` select Simplified Chinese. `zh-TW`, `zh-HK`,
`zh-MO`, and `zh-Hant` select nothing, so the app stays in English: there is no Traditional
Chinese catalog yet. Without the variable the app is in English: the system's
language (`LANG`) does not choose one. Where this page says that German shows an entry or a
dialog, the other languages do the same from their own catalogs.

Each language also has its own list wording ("A, B und C", "A, B et C", "A, B y C",
"A, B e C", "A、B 和 C"), thousands
separator for Onshape API call counts, and estimate units (French writes Go and Mo). French sets
a no-break space before `:`, `;`, `?`, and `!`, and inside « ».

The result card's notes and losses follow the language where the
[note catalog](#the-converters-notes) has the sentence. Other messages supplied by the
converter, operating system, external programs, and report service retain their supplied
language. The Discord bot message also stays English
because it is input to the bot. Translating a surrounding explanation does not
rewrite these values.

Result cards translate the converter's sentences that have their own catalog entry: the status
word, the history outcome, plain notes, the circuit board card, the SolidCraft version notice,
and the progress of a running conversion. A converter sentence without an entry, including a
reason inside a translated one, stays as the converter wrote it.
The app recognizes these sentences by their English, so reword one in the code and in `en.json`
together; the Rust tests take the sentences from the code and fail when the two part.

A sentence that can stand without a design's name has a text of its own for that case. Don't
put words such as "the design" into `{name}`: they need a different grammatical form in each
sentence.

Errors shown in a window or a notification are in the selected language, including install,
update-check, link-record, and CAD Lifeboat errors. A failed update's card shortens an error by
the recovery advice of its language, so an error and its advice (`update_package.advice_*`)
must be translated with the same words. The system's reason, network details, HTTP codes, log
paths, file names, and processor names inside a message are not translated.

Some text stays English on purpose, because it is pasted into bug reports, searched for, or read
by another program:

- messages printed in the terminal: the desktop app's and Dutchman Sync's startup errors and
  command-line help
- log lines, the activity log, the saved full log, and the JSON reports
- the messages copied for a Discord direct message or a GitHub issue, and the prompt copied for
  an AI assistant
- commands, file contents, settings keys, format names, and codes

Draw window text with the locale the window is handed, or with `i18n::current_locale()`.
`Locale` has no `Default`, and `check-german-ui.py` rejects a fixed `Locale::En` that is handed
on as the language to draw in. Comparing with it, matching it, and listing it are fine. Where
English is wanted, say so with a comment containing "English on purpose".

`python3 scripts/check-german-ui.py` walks the GUI Rust source for literal widget
text, including nested labels, tooltips, dialog titles, and formatted labels. The
script also checks every language's catalog: ids in the code without English, ids in a catalog
that English no longer has, `Text` variants that no code draws, empty texts, and placeholders
that differ. A reviewed language must also translate every id from the current English. Its unit tests run with the CI
script tests. Each migrated widget must reference its `Text` variant directly;
reverse lookups by English text are rejected. Variant names describe the control,
while existing catalog ids remain stable. Rust catalog tests additionally walk
every `Text` key and verify placeholder names. Historical fallback tests use a
synthetic, test-only locale with every entry pending; German UI tests exercise
the real translated catalog. Add new widget text to the catalogs rather than leaving it as
a literal. Short labels and wrapping explanations help the 1280×800 window fit.

## Chinese fonts

Neither the app's fonts nor egui's defaults have Chinese characters, and a font that does is
larger than the rest of the download, so the app uses one the computer has. It looks only when
Chinese is selected, and only in a process that draws a window: on Windows for Microsoft YaHei,
DengXian, SimHei, or SimSun; on macOS for Hiragino Sans GB, Heiti, Songti, Arial Unicode, or
PingFang; on Linux for what `fc-match` answers within two seconds, then for Noto Sans CJK,
WenQuanYi, or Droid Sans Fallback in their usual folders. A font is used only if it draws every
Chinese character and full-width mark in the Chinese catalog.

The app draws a variable font at its default weight. Some, such as the variable Noto Sans CJK,
default to hairline thin, so such a font is used only when there is no other: thin Chinese can
still be read. The font is added behind the app's own, which still draw Latin text. With none
found, the app is in English and says why at the top of its window.

In Chinese text, one space separates Chinese characters from Latin letters, digits, and
placeholders, and there is none beside full-width punctuation. Write the space around a
placeholder; the app drops it when the value put there is itself Chinese.

## The files

All catalogs are in `crates/dutchman-gui/locales/`:

- `en.json` is the source: each string's stable id and its English.
- `languages.json` records whether each other language is a `draft` or `reviewed`.
- `<tag>.json` holds one language's translations. Each entry keeps the English it was made
  from, so a later change to the English is caught:

  ```json
  {
    "diagnose.close": { "source": "Close", "text": "…" }
  }
  ```

- `<tag>.pending.json`, for a reviewed language only, lists ids still waiting for a
  translation. It stays empty. Draft languages have no such file.

The app shows English for a missing translation and for one whose `source` no longer matches
the English, so a reworded string never shows an out-of-date translation.

## Adding or changing an English string

1. Add the id to `texts!` in `crates/dutchman-gui/src/i18n.rs` and draw it with
   `i18n::text(locale, Text::…)`.
2. Add the id and its English to `en.json`, and its German translation to `de.json`. You do
   not need to touch a draft language.
3. Give each place its own id, even where the English is the same today: a heading and a
   dialog title that both read "Check a folder" may need different words in another
   language.
4. When you reword an existing string, change it in `en.json`, translate it again in `de.json`,
   and copy the new English into its `source`. A draft keeps its old translation, which a
   reviewer can adapt; the check lists it, and the app shows English until then.
5. When you remove a string, run `python3 scripts/check-german-ui.py --drop-removed` to delete
   its translations from every language.

## Placeholders

A string with values in it names each one in braces, such as
`"Checked {done} of {total} designs"`. List the names after the id in `texts!`
(`DoctorProgress => "doctor.progress" [done, total],`) and fill them in with
`i18n::format(locale, Text::…, &[("done", …), ("total", …)])`. Values are text: format
numbers in the code before passing them.

A translation keeps every placeholder of its English, spelled the same, and may put them in
any order. Placeholders are filled in once: a value that contains braces is shown as it is.

## Translating

In `<tag>.json`, give the id the current English as `source` and your translation as `text`.
`python3 scripts/check-german-ui.py` lists what a draft has yet to translate or update. A
reviewed language takes translations only from people who speak it; please don't submit
unreviewed machine translation to one.

The German for the messages that the windows, result cards, and progress lines used to show in
English has not had a review by a native speaker yet. Corrections from German speakers are
welcome.

## Draft languages

A draft language is a complete or partial first translation that no native speaker has reviewed
yet. It may have been written without one, so expect wrong terms and unnatural sentences.
`languages.json` marks it `"status": "draft"`, the app offers it only through
`DUTCHMAN_LANGUAGE`, and it may lag behind the English: a missing or older translation is
listed by the check, never a failure.

French, Spanish, Brazilian Portuguese, and Simplified Chinese are drafts. French addresses the
reader as *vous*. Spanish is neutral, with *usted* or impersonal wording. Portuguese uses
*você* and Brazilian CAD vocabulary. Chinese uses the terms of SolidWorks's Chinese version,
addresses the reader as 您, and uses full-width punctuation. All keep product names, format
names, and the menu names of other programs as written.

| English | French | Spanish | Portuguese (Brazil) | Chinese (Simplified) |
| --- | --- | --- | --- | --- |
| design | conception | diseño | design | 设计 |
| part | pièce | pieza | peça | 零件 |
| body | corps | cuerpo | corpo | 实体 |
| feature, feature history | fonction, historique des fonctions | operación, historial de operaciones | recurso, histórico de recursos | 特征、特征历史 |
| sketch | esquisse | croquis | esboço | 草图 |
| joint | liaison | unión | junta | 联接 |
| mate | contrainte | relación de posición | posicionamento | 配合 |
| assembly | assemblage | ensamblaje | montagem | 装配体 |
| add-in | complément | complemento | suplemento | 插件 |
| circuit board | circuit imprimé, carte | placa de circuito, placa | placa de circuito, placa | 电路板 |
| output folder | dossier de sortie | carpeta de destino | pasta de saída | 输出文件夹 |
| report (noun) | rapport | informe | relatório | 报告 |
| settings | paramètres | configuración | configurações | 设置 |
| update | mise à jour, mettre à jour | actualización, actualizar | atualização, atualizar | 更新 |
| count (statistics) | décompte | recuento | contagem | 计数 |
| direct message | message privé | mensaje directo | mensagem direta | 私信 |

Modeling and interface terms in the two newer catalogs:

| English | Portuguese (Brazil) | Chinese (Simplified) |
| --- | --- | --- |
| extrude, fillet, chamfer, shell | extrusão, filete, chanfro, casca | 拉伸、圆角、倒角、抽壳 |
| thread | rosca | 螺纹 |
| dimension | cota | 尺寸 |
| timeline | linha do tempo | 时间线 |
| release (a published version) | versão | 发布版本 |
| source file (never bare "origem", the CAD origin) | arquivo de origem | 源文件 |
| circuit board component | componente | 元件 |
| private (sending) | de forma privada | 私密 |

To review a draft as a native speaker:

1. Run the app with `DUTCHMAN_LANGUAGE=fr` (or `es`, `pt-BR`, or `zh-CN`) and go through the
   windows you can reach.
2. Read the whole of `<tag>.json`, including the messages you cannot easily reach. Each entry
   shows the English beside the translation.
3. Correct what is wrong, translate what `python3 scripts/check-german-ui.py` lists for the
   language, and update the glossary above if you change a term.
4. Run the check again and open a pull request that says you speak the language and have read
   every entry.

A language stops being a draft when a native speaker has done this, the check lists nothing for
it, and we merge the change that sets its status to `reviewed`. From then on it follows the
same rules as German: every text translated from the current English, and translations only
from people who speak it.

## The converter's notes

The converter writes each note about what was kept, changed, or lost as an English sentence
with names and numbers in it. The JSON report, saved logs, exit messages, and problem
reports keep that English. The desktop result card shows the selected language: loss lines,
component headings, the assembly line with its causes, parts that are missing or unplaced, errors
already in the source file, and why a history or a feature was not kept. The plugin's German
report uses the same sentences.

They are in `crates/dutchman-core/notes`: `en.json` has one English template per sentence,
and `de.json`, `fr.json`, `es.json`, `pt-BR.json`, and `zh-CN.json` translate them, each entry
with the English it was made from. All five are drafts, German included: none of these
sentences has been reviewed by a native speaker. (The short plain sentences that lead many
notes are older, and are in the app's own catalogs.)

A sentence is translated only when a whole template matches it and every value in it is of
the expected kind, so a new one, a reworded one, or a doubtful match shows in English. Only the notes people meet most have entries; reasons without one stay in
English inside a translated sentence.

Each entry of `en.json` names the source file that writes its sentence, as `file` in this
repository or `cadmpeg` in the pinned cadmpeg. Where the code builds the sentence from
pieces, `anchor` is the string in that file. `python3 scripts/check-note-text.py` fails when
the file no longer has it, or when `text` no longer agrees with it. If you reword a note,
update both the entry's `text` and its `anchor`; you do not need to translate it, and the
check lists the translations left to do. Entries for cadmpeg's notes can be checked only where
Cargo has fetched the pinned cadmpeg: the check says when it has not, and CI requires it in
the job that runs Clippy. An entry may have a `code`, which limits it to notes with that loss
code, `"clause": true` marks one part of a sentence joined with "; ", and `"nested": true` a
fragment that is only translated inside another entry.

A placeholder's name says what it may stand for, and a value of another kind keeps the whole
sentence in English. `{count}`, `{missing}`, `{total}`, `{rebuilt}`, `{placed}`, and `{empty}`
are numbers; `{part}` is one part's name in quotes, and `{name}` a name the template quotes;
`{kind}` is one feature kind; `{kinds}` counted joint kinds; `{path}` a folder; `{names}` a
list; `{components}` the start of an assembly line. `{reason}`, `{why}`, `{names}`, and
`{components}` are translated in turn. A new placeholder name needs a rule in `fits` in
`note_text.rs`.

A translation must keep the exact meaning of "kept", "left out", "flattened", "not
verified", and "differs". The terms used:

| English | German | French | Spanish | Portuguese (Brazil) | Chinese (Simplified) |
| --- | --- | --- | --- | --- | --- |
| kept, retained | beibehalten | conservé | conservado | mantido | 保留 |
| left out | ausgelassen | omis | omitido | deixado de fora | 略去 |
| not written | nicht geschrieben | non écrit | no escrito | não gravado | 未写出 |
| history flattened | ohne Verlauf übernommen | historique aplati | historial aplanado | histórico achatado | 历史已扁平化 |
| not verified | nicht überprüft | non vérifié | sin verificar | não verificado | 未验证 |
| differs | weicht ab | diffère | difiere | é diferente | 不一致 |
| not mapped yet | wird noch nicht übertragen | pas encore transposé | todavía no se traslada | ainda não convertido | 暂未支持映射 |

## Checks

`cargo test -p dutchman-gui --locked` checks that every id in the code has English and that the
English catalog has no other ids, that each language has a status, that no catalog has an id
English lacks or an empty text, that a reviewed language translates every id from the current
English, that every English string has exactly the placeholders the code fills in, and that
each current translation keeps them.

Every window follows `DUTCHMAN_LANGUAGE`; `LANG` does not choose a language. Rust tests that
need a window to start in another language run themselves again with the variable set
(`src/language_test.rs`). The screenshot tests set the variable in an isolated child process.

The drop zone’s “Circuit boards: {programs}” line and its list conjunction use the catalogs.
Program names come from the Electronics module and are not translated.

SolidCraft check estimates and running-check messages use the catalog templates at the
desktop boundary. Design names remain unchanged. The ignored `check_estimate_bilingual_screenshots`
and `running_step_bilingual_screenshots` UI tests render English and German in both themes at 1280×800.

These tests also save English-left/German-right comparisons (2560×800), with each
app window at 1280×800, and Markdown indexes in the CI screenshot artifact. They
assert that the estimate and running-check labels stay within the window.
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
run in the screenshot workflow's `--test all ui::` target; the Sync unit tests remain in place.

Memory ranges whose lower end rounds to zero say **up to 1.8 GB**
(**bis zu 1,8 GB** in German), rather than starting at 0.0 GB.
Decimal commas apply only to numeric estimates; design names and extensions stay unchanged.

The SolidCraft plugin keeps its own dialog catalogs in
`crates/dutchman-plugin/locales/en.json` and `de.json`. All option titles, help text,
and axis choices have English and German entries. The dialog uses the host's explicit
`locale` (`de`, including regional variants, or `en`); switching back to English restores
the English labels. Hosts that supply no locale keep the English manifest text.
Product names, file names, and option values stay unchanged. These fields contain no
formatted decimal numbers. Tests check both catalogs recursively for matching keys,
nonempty text, and unchanged choice values. The plugin has no screenshot test.
