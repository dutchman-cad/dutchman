### Fixed

- A part could lose whole bodies and still count as converted, when we didn't notice those
  bodies in the file. Dutchman now compares the result with the preview the file keeps for the
  screen: when the preview is larger, the result is partial and the report says so.
