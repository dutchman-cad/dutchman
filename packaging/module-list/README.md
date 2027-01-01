# Dutchman community modules

This is the list that `dutchman module list` reads, from
`https://raw.githubusercontent.com/dutchman-cad/modules/main/index.json`. There is no website.

**The commands are not in a released version of Dutchman yet, and the list is still empty.** If
you are working on a module, tell us in [Dutchman's issues](https://github.com/dutchman-cad/dutchman/issues).

A module is a separate program, `dutchman-<name>`, that adds a file format to Dutchman. Unless its
entry says `official`, it is made by someone else. **A module runs with all of your rights on your
computer. We do not maintain other people's modules, and we have not done a security review of
them.** Dutchman says so before it installs one.

## Writing a module

A module can be written in any language. Dutchman runs it with a few fixed commands and exchanges
files and JSON with it. How that works is still a draft: see
[the discussion about modules that write](https://github.com/dutchman-cad/dutchman/issues/1999),
and tell us there what you need.

If you write Python, start from
[`examples/module-python`](https://github.com/dutchman-cad/dutchman/blob/main/examples/module-python/README.md): one file, standard library
only, with a README on making one program for each system.
[`examples/module-python-parts`](https://github.com/dutchman-cad/dutchman/blob/main/examples/module-python-parts/README.md)
is the same for an assembly: it writes a parts list.

Before you ask for a listing, check your module with Dutchman:

```sh
dutchman module check ./target/release/dutchman-<name>
```

It runs your program on a small design built into Dutchman and says, point by point, whether it
keeps the contract: `info`, the file it writes, its report for each step, its exit codes, and how
it treats fields and kinds of steps that it does not know. Fix every point that failed. A point
that was not checked says why. See [Check a module you wrote](https://github.com/dutchman-cad/dutchman/blob/main/docs/modules.md#check-a-module-you-wrote).
The check is for you: we do not ask for its output, and passing it is not a review.

## What is here

| Path | What it is |
|---|---|
| `modules/<name>.json` | One file per module: its entry. |
| `index.json` | Every entry in one file. Built from `modules/`; do not edit it by hand. |
| `dutchman.module-list-1.schema.json` | The JSON schema of an entry and of `index.json`. |
| `build-index.py` | Checks every entry, then builds `index.json`. |
| `make-entry.py` | Writes your entry from the files of your release. |
| `example/example-module.json` | An example entry that shows every field. It is an example only: do not list it. |
| `example/release.yml` | An example GitHub Actions workflow that builds a Rust module for the four platforms. |

## Get a module listed

1. Publish your module as a public GitHub repository, with a license, and make a release.
2. Attach one file to the release for each computer you support. A file is either the program
   itself or a `.zip` or `.tar.gz` that holds exactly that one program, named `dutchman-<name>`
   (`dutchman-<name>.exe` on Windows), with no folders and nothing else in it. On a Mac, make the
   archive with `COPYFILE_DISABLE=1 tar -czf`, or it also gets hidden `._` files, and Dutchman
   refuses it. The platforms are
   `x86_64-pc-windows-msvc`, `macos-universal`, `x86_64-unknown-linux-gnu`, and
   `aarch64-unknown-linux-gnu`.
   If your module is written in Rust, `example/release.yml` does this step: copy it to
   `.github/workflows/release.yml` in your own repository, set `MODULE`, and push a tag. It builds
   the four files, checks what the program says about itself, and attaches them to a draft release.
   Look at the draft, and publish it.
3. Put the files you attached in one folder, and run `python3 make-entry.py FOLDER` in a copy of
   this repository. Use the very files from the release: a new build has another checksum. It needs
   Python 3.9 or newer and nothing else, runs none of the files, and never uploads or downloads. It
   asks for what it can't see in the files, works out each size and SHA-256, checks names,
   platforms, and archives the way Dutchman does, and writes `modules/<name>.json`. A file's
   platform comes from its name; when the name has none, add `--file PLATFORM=FILE`. When something
   is not right, it writes nothing and says what to change. `python3 make-entry.py --help` shows
   how to give every answer as an option.
4. Read the entry it wrote. You can also write one by hand, from `example/example-module.json`. The
   file name is the module's name: at most 40 lowercase letters, digits, and hyphens, starting with
   a letter and not ending with a hyphen. Names of Dutchman's own programs and commands are taken,
   and so are names that look like one of them or like another module (`widget` and `w1dget`).
   Every download must be a release file of the repository you name, at
   `https://github.com/<owner>/<repo>/releases/download/<tag>/<file>`.
5. Run `python3 build-index.py`, and open a pull request with your file and the new `index.json`.
   It says what to change for each rule your entry breaks.

Two fields are optional. `"assemblies": true` says that your module takes an assembly, and `false`
that it takes single parts only; it should be what your program's `info` says. `"help"` is the
`https` address of a page with help. Leave out what you don't want to say. A version of Dutchman
from before these fields ignores them and still lists your module.

To publish a new version, run
`python3 make-entry.py FOLDER --from modules/<name>.json --version 1.1.0`. It keeps your other
answers and writes the new version and files. To take a module off the
list, add `"withdrawn": {"reason": "..."}`: Dutchman will refuse to install it and warn whoever has
it installed. A name that two entries share is left out of the list until one is removed.

## What we check

Before an entry is merged we check that:

- it follows the schema, and `python3 build-index.py --check` passes (it also refuses a field
  that is there twice or that nothing reads, and a name that looks like another);
- the download addresses are release files of the repository in the entry;
- each file's size and SHA-256 match the download;
- the program answers `info` with the entry's name, version, and interface (1);
- the repository is public and names a license.

We do not read your code, and we do not test what your module does with your files.

## What `standing` means

We decide which one an entry gets, not its author.

- `official`: made and released by the Dutchman project.
- `community`: made by someone else, and its entry passed the checks above.
- `unverified`: listed, and we claim nothing more.

## What Dutchman does with the list

`dutchman module list` shows the list and which modules you have, and
`dutchman module info NAME` shows everything your entry says. `dutchman module install NAME`
shows who made the module and where it came from, with the warning above, and asks before it goes
on. It checks the size and SHA-256 of the download against the entry before it opens the file,
runs the program once to ask `info`, and puts it in your modules folder only if the answer matches
the entry's name, version, and interface. When the program reads or writes other file types than your
entry says, or says something else about assemblies, Dutchman tells whoever installs it. Dutchman treats everything in the list as untrusted: it refuses a list over 4 MiB or
2,000 modules, leaves out an entry that breaks the schema or has a field twice, and prints only
plain text.
