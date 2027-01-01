### Command line and install

- `dutchman module write` and `dutchman module export` take several files and folders with
  `--out-dir DIR`, and keep the folder structure. One file that fails does not stop the rest, files
  that are already there are skipped, and `--json` prints one `dutchman.module-many/1` report. See
  [Several files and folders](docs/command-line.md#several-files-and-folders).
- `dutchman convert FOLDER --with MODULE` works for a folder. The module reads only the files whose
  type Dutchman does not read itself, and the names of the other designs stay the same.
- Converting a folder now names the subfolders that could not be searched, in the text and in
  `folders_not_searched` of the JSON report.
