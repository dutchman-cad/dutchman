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
| `example/example-module.json` | An example entry that shows every field. It is an example only: copy it, do not list it. |

## Get a module listed

1. Publish your module as a public GitHub repository, with a license, and make a release.
2. Attach one file to the release for each computer you support. A file is either the program
   itself or a `.zip` or `.tar.gz` that holds exactly that one program, named `dutchman-<name>`
   (`dutchman-<name>.exe` on Windows), with no folders and nothing else in it. On a Mac, make the
   archive with `COPYFILE_DISABLE=1 tar -czf`, or it also gets hidden `._` files, and Dutchman
   refuses it. The platforms are
   `x86_64-pc-windows-msvc`, `macos-universal`, `x86_64-unknown-linux-gnu`, and
   `aarch64-unknown-linux-gnu`.
3. Work out each file's size in bytes and its SHA-256: `sha256sum file` on Linux,
   `shasum -a 256 file` on a Mac, or `certutil -hashfile file SHA256` on Windows.
4. Copy `example/example-module.json` to `modules/<name>.json`, and fill it in. The file name is
   the module's name: at most 40 lowercase letters, digits, and hyphens, starting with a letter and
   not ending with a hyphen. Names of Dutchman's own programs and commands are taken; the check in
   step 5 tells you. Every download must
   be a release file of the repository you name, at `https://github.com/<owner>/<repo>/releases/download/<tag>/<file>`.
5. Run `python3 build-index.py`, and open a pull request with your file and the new `index.json`.

To publish a new version, change `version` and the files in your entry. To take a module off the
list, add `"withdrawn": {"reason": "..."}`: Dutchman will refuse to install it and warn whoever has
it installed. A name that two entries share is left out of the list until one is removed.

## What we check

Before an entry is merged we check that:

- it follows the schema, and `python3 build-index.py --check` passes;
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

`dutchman module list` shows the list and which modules you have. `dutchman module install NAME`
shows who made the module and where it came from, with the warning above, and asks before it goes
on. It checks the size and SHA-256 of the download against the entry before it opens the file,
runs the program once to ask `info`, and puts it in your modules folder only if the answer matches
the entry. Dutchman treats everything in the list as untrusted: it refuses a list over 4 MiB or
2,000 modules, leaves out an entry that breaks the schema, and prints only plain text.
