### Command line and install
- `dutchman onshape fetch --min-interval SECONDS` (MCP `onshape_fetch`: `min_interval`) spaces Onshape API calls at least that far apart, and one fetch from the next, so a batch can stay under Onshape's rate limit. The default is 0, no added wait, and a 429 still waits for `Retry-After`.
