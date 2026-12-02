### Command line and install

- A release candidate now calls itself `X.Y.Z-rc.N` in `dutchman --version`, the desktop app, its reports and the update check, instead of the final `X.Y.Z`, so a tester on a candidate is offered the final release. Update checks order versions by semver with pre-releases (`0.2.0-rc.1 < 0.2.0-rc.2 < 0.2.0 < 0.2.1`); final builds are never offered a candidate. Final and source builds are unchanged.
