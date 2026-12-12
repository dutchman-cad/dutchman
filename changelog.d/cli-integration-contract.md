### Command line and install
- Add `version --json` for build, report schema, and input format discovery, and document the stable conversion report contract.
- Return exit code 3 for partial conversions with unplaced parts; successful conversions retain code 0.
- Clean pending atomic output files on handled cancellation, keeping incomplete designs out of the destination path.
