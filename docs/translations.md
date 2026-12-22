# Translating the desktop app

The desktop app has English and German catalogs, and first drafts in French, Spanish, Brazilian
Portuguese, and Simplified Chinese that await review by native speakers (see
[Draft languages](#draft-languages)). German covers every
`Text` key, including update, privacy, Onshape, Fusion export, diagnosis, and reporting dialogs.
The conversion page uses the catalogs for its controls, file dialogs, headings,
buttons, and tooltips. Product and format names remain unchanged. Numeric values
use decimal commas in German, French, Spanish, and Portuguese; file names, paths, URLs, and version
strings do not.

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

Messages supplied by the converter, operating system, external programs, and report
service retain their supplied language. The Discord bot message also stays English
because it is input to the bot. Translating a surrounding explanation does not
rewrite these values.

Install errors for Windows installer, Scoop, and AppImage updates, the release download and
checksum errors, the portable ZIP update errors, and the update download's progress line have
catalog entries in both languages. Like the other package-manager errors, they are still shown
in English, so the update card can shorten them by their English advice. The system's reason,
network details, HTTP codes, log paths, file names, and processor names inside them are not
translated.

Errors about a design's link record, the report attachment, handing a design to Dutchman or
another Dutchman instance, and opening a design in SolidCraft also have catalog entries in both
languages and are still shown in English. The paths, program names, and system reasons inside
them are not translated.

The update check's cache and server errors, and the CAD Lifeboat request errors for a missing
home folder or a job id that cannot be made, have catalog entries in both languages too. They
are still shown in English, and the system's reason inside them is not translated.

The desktop app's startup errors in the terminal, for a missing or unknown command-line argument,
a design or link record that cannot be found, another instance that cannot be reached, and
graphics that do not start, have catalog entries in both languages as well. They are still
printed in English, and the argument and system reason inside them are not translated.

Dutchman Sync's startup errors in the terminal, for a program or config folder that cannot be
found, a running copy that cannot be checked or listened for, and a window that cannot open, and
the two engine reasons in its cannot-watch notification, for an output folder that cannot be
created and a converter that cannot start, have catalog entries in both languages as well. They are still shown in English, and the system
reason inside them is not translated.

Its Start at login errors, for a login entry that cannot be written or removed, its `--add` and
unknown-argument usage messages, and the message for a pause or resume that cannot be saved
have catalog entries in both languages too. They are still shown in English, and the folder,
argument, and system reason inside them are not translated.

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

## Checks

`cargo test -p dutchman-gui --locked` checks that every id in the code has English and that the
English catalog has no other ids, that each language has a status, that no catalog has an id
English lacks or an empty text, that a reviewed language translates every id from the current
English, that every English string has exactly the placeholders the code fills in, and that
each current translation keeps them.

The circuit board model-folder controls and source messages accept an explicit
`DUTCHMAN_LANGUAGE=de` (or `de-DE`) override; `LANG` does not select these messages.
Other windows retain their current language handling. The screenshot test sets
this override in an isolated child process.

The drop zone’s “Circuit boards: {programs}” line and its list conjunction use the catalogs.
Program names come from the Electronics module and are not translated.

SolidCraft check estimates and running-check messages use German catalog templates at the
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
