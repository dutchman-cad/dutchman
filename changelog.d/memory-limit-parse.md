### Command line and install

- Refuse diagnostic memory limits that round to zero or overflow, and name the option to adjust.
- Accept memory ceilings above installed RAM and give non-null `memory_mb` precedence over `memory_limit_mb` when both are supplied.
