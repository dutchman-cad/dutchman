### Desktop app

- The SolidCraft plugin reads SolidCraft's own fuel, time and memory limits instead of assuming 100 billion steps and five minutes, so on SolidCraft 0.53 only a design too big for 4 GiB is sent to the Dutchman app. It needs SolidCraft 0.52.0 or newer.
- The SolidCraft plugin installs again: Onshape bundles are registered as `.onshapebundle`, because SolidCraft refuses a hyphen in an extension. Dutchman reads `.onshapebundle` and `.onshape-bundle` alike.
