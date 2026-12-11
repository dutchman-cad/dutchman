# PR #1632 CI fixes

The Ubuntu log `149712472988.log` contains 14 distinct failures (retries and
summary entries deduplicated). The Windows log reports the same handler and
command-constructor problems in the tests available on that OS.

## Causes and fixes

`run_cli` installs the share scratch cancellation handler before dispatching any
command. Watch and sync watching then attempted a second `ctrlc::set_handler`,
which fails before scanning or emitting events. Use the single installed handler:
watch and sync register a shared stop flag; signals set it so their existing loops
finish work and save state. Other commands retain pending-write cancellation,
scratch cleanup and exit 130. No JSON event fields or destinations change.

The diagnostics panic is **not** a JSON contract mismatch. Its stderr says
`Ctrl-C signal handler already registered` at the success assertion. Keep all
existing event expectations unchanged. The code diff removes the second handler
registration from watch and sync and adds graceful stop dispatch to share_scratch.

| Failure | Cause and fix |
| --- | --- |
| `dutchman::background_commands background_commands_use_shared_helper` | Raw `Command::new` in Unix cancellation tests violates both the source guard and clippy; use `dutchman_core::background_command` for child and kill commands. |
| `dutchman::diagnostics watch_writes_diagnostics_while_keeping_event_output_unchanged` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::sync onshape_is_skipped_even_when_the_snapshot_is_missing` | Duplicate handler registration aborts startup; use the shared graceful stop flag. The child exits before producing an event, disconnecting the reader. |
| `dutchman::sync watching_converts_a_saved_source_once_it_settles` | Duplicate handler registration aborts startup; use the shared graceful stop flag. The child exits before producing an event, disconnecting the reader. |
| `dutchman::watch a_later_same_stem_input_cannot_replace_another_inputs_design` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch a_published_design_gets_a_link_record_naming_its_inbox_file` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch a_scan_larger_than_the_worker_pool_finishes` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch alternate_format_and_unrelated_report_sidecars` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch failure_is_recorded_once_and_unrelated_outputs_are_protected` | Duplicate handler registration aborts startup; use the shared graceful stop flag. The startup failure prevents the expected failed-file event. |
| `dutchman::watch nested_conversion_hash_restart_and_changed_content` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch output_symlinks_and_outputs_inside_the_inbox_never_write_to_it` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch read_only_inbox_and_modified_owned_output_are_protected` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch a_hard_restart_reuses_saved_hashes` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |
| `dutchman::watch polling_settles_changes_and_sigterm_saves_state` | Duplicate handler registration aborts startup; use the shared graceful stop flag. |

## Validation

Existing diagnostics, sync, watch (including SIGTERM state persistence), and
cancellation integration tests cover these paths; their expectations are retained.
No cargo commands were run, as required by this brief. Rust compilation, clippy,
and rerunning all 14 failing tests remain for draft CI. No buildq job was started.
