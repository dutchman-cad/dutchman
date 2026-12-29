# Windows installer

`dutchman.wxs` is the per-user x64 package. Release builds install WiX 4.0.6 and
`WixToolset.UI.wixext/4.0.6` together as build tools, render the app SVG with the `ico`
example, and call `scripts/windows-msi.ps1`. No WiX runtime is shipped. The fixed
UpgradeCode identifies this product across major upgrades. Keep it and the existing
component identities stable. Windows Installer versions have three fields capped at
255.255.65535; the build refuses versions it cannot represent.

`wizard.wxs` owns the UI using the extension's stock dialogs and one small options dialog:
Welcome, License, options, progress, and finish. `en-us.wxl` supplies our welcome sentence.
There is no folder chooser: the updater requires `%LOCALAPPDATA%\Programs\Dutchman`.
Maintenance offers repair and remove. Resume, cancel, error, and files-in-use dialogs are
included; Restart Manager can offer to close a running Dutchman.

The options dialog's **Add a shortcut to the desktop** checkbox starts unchecked. Its
component has its own fixed Guid and HKCU `DesktopShortcut` key path under
`Software\Dutchman CAD\Dutchman Convert`. AppSearch restores that choice for upgrades,
including silent ones; a choice made in the wizard takes precedence. The shortcut and its
registry value are removed on uninstall. A first silent install without a choice adds
neither. `ADDDESKTOPSHORTCUT=1` requests the shortcut; `ADDDESKTOPSHORTCUT=0` clears it on
an upgrade.

The finish page's **Open Dutchman now** checkbox starts checked when someone runs the wizard,
for a first install or over an older version. Only the Finish button can call `OpenDutchman`, an immediate, impersonated action
on the installed GUI executable with `asyncNoWait`. The GUI is a Windows subsystem program,
so it opens without a console. The action excludes silent installs, the desktop updater, repair, and
uninstall, and has no execute-sequence entry. The updater's silent invocation stays unchanged.

The license RTF is generated from the repository's `LICENSE` by
`scripts/windows-license-rtf.py` into the output folder during each MSI build. Do not keep
a separate license text or check in the RTF.

`banner.svg` and `dialog.svg` are original artwork using the Dutchman mark, ink `#0E1A24`,
teal `#1F7A6A`, amber `#D98E2B`, and a light drafting ground. There is no text in the art.
The banner's left side and the dialog's right two thirds stay plain for stock dialog text.
Their checked-in BMPs are uncompressed 24-bit RGB, 493 × 58 and 493 × 312. To render them
with ImageMagick:

```sh
magick -background '#F4F6F3' assets/windows/banner.svg -alpha off -type TrueColor -depth 8 BMP3:assets/windows/banner.bmp
magick -background '#F4F6F3' assets/windows/dialog.svg -alpha off -type TrueColor -depth 8 BMP3:assets/windows/dialog.bmp
```

The package owns its executables, license notices, bundled skills and docs, installed
AGENTS.md, HKCU registration, Start menu shortcuts, optional desktop shortcut, and user
PATH entry. The guide fragment is generated at build time by `scripts/package-docs.py`,
including removal rows for its folders. It never owns settings or logs. Its `InstallDir`
registry value, together with the current executable's expected per-user location,
identifies MSI copies to the updater; see [desktop updates](../../docs/desktop.md).

The release workflow exercises installation, upgrades from a synthetic lower version and
over a second build of the same version, downgrade refusal, repair, and uninstall on Windows.
`MajorUpgrade` allows same-version upgrades because release candidates carry one version.
`scripts/test-windows-msi.ps1` keeps every package check and calls
`scripts/windows-msi-pages.ps1` to walk the wizard with UI Automation. That helper saves each
page to `dist/installer-pages/`, checks both finish-checkbox choices, and stops the app it
opens by process id. All waits have time limits. The workflow keeps the PNGs and MSI logs
in separate artifacts even on failure. The release workflow checks MSI checksums and
creates versionless copies alongside the ZIP and its checksum.

The Windows job also applies the release ZIP over a portable folder while a renamed
`cmd.exe` waits on stdin at `dutchman-gui.exe`. It checks the new programs, bundled guides,
and `.old` cleanup without needing a GUI renderer.

Offline XML, license, and artwork checks run with:

```sh
python3 -m unittest discover -s scripts/tests -p test_windows_installer.py -v
```
