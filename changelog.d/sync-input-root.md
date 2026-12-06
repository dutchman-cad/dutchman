### Desktop app

- Sync and `dutchman sync` now notice edits to the files a tscircuit board imports when the converted design is saved in a folder below the board, such as `out/`. Before, those files were looked for in the wrong folder: a one-shot sync converted the board again every time, and a watch missed edits to them.
