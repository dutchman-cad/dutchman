# Switch history investigation

Status: blocked on the private-input diagnostic; no projector change made.

## Extrudes

The projector dispatches typed `extrude` operations in `design_history/ops.rs`,
including thin body output through `dress_up::thin_operands`. The cause of the
reported native fallback is unconfirmed. No fix or synthetic regression test can
be selected until the pinned decoder's operation shape is available.

## Holes

The projector dispatches typed `hole` operations to `design_history/hole.rs`.
The rejected operand, or whether the decoder emits a native operation instead,
is unconfirmed. No fix made.

## Mirrors

The projector handles mirror layouts through typed `pattern` operations in
`design_history/pattern.rs`. The decoder's operation shape is unconfirmed.
No fix made.

## Diagnostic

Submitted exactly one private history job through buildq, job
`1796945669.509984-aa577ff5`. It remained queued: eligible workers were occupied
or at their memory limits. It did not print EXIT before this lane finished.
The standing lane rule prohibits waiting for a build slot unless the brief
explicitly requires waiting for EXIT.

The scratch scripts `.lane/job.sh` and `.lane/summarize.py` build the pinned
cadmpeg CLI, dump on the private worker, and reduce operations to aggregate
schema-key and operation-tag counts. Raw data and build logs remain in the
worker scratch directory; only `out/*.counts.txt` is requested back. The probe
has not yet identified per-feature projector rejections and needs refinement
for that part of the acceptance criteria. No private design data is included
in these notes.

## Validation still required

Run the private diagnostic to completion, identify each affected operation and
its exact rejected field keys, then implement and test the matching synthetic
operation shapes. If the decoder emits native operations, identify the source
record and stop as requested. No build, test, formatting, or CI checks were run;
only source inspection was completed.
