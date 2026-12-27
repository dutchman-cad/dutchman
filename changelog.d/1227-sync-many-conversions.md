### Fixed

- `dutchman sync` stays fast after many conversions. It read the list of earlier outputs again for every design it looked at; now it reads it only for a design whose source file is missing.
