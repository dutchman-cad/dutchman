### Command line and install
- Fix watch and sync watching stopping before their first event because a shutdown handler was already installed. Preserve graceful shutdown and saved watch state.
