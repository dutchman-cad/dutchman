### Reports

- A design with a step that SolidCraft can't rebuild no longer counts as fully converted. The report
  names the step and says what to do, and the exit code is 3.
- When the check of the finished design runs out of time or memory, the summary says how many steps
  weren't checked. The JSON report has the same numbers in `unchecked_steps`.
