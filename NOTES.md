# Assembly appearance follow-up

Compared origin/main...origin/cadmpeg-main-switch for dutchman-solidcraft/src.
No expected values or assertions changed. Existing synthetic assembly tests are the
regression coverage. Cargo tests are reserved for CI by this brief.

## saved_wire_edges_keep_the_solid_appearance_in_each_placement

The appearance mapper already records STEP-derived names in default_bodies and
History::import_body_names suppresses their explicit serialization. The assembly
import path instead copied the internal feature's body_names directly after name
allocation. Use import_body_names, as the document writer does, preserving the
internal correspondence for the appearance of every placement.

## saved_wire_edges_keep_the_solid_bodys_original_name

Same bypass: internal correspondence names were exposed as explicit import names.
The assembly path now honors the default-name marker, leaving STEP to supply the
existing Block / Stored solid name. No additional STEP product rewriting added.

## an_unwritable_sibling_keeps_the_written_bodys_appearance

The sibling has a region with an explicitly empty shell membership list and a
face with a reverse shell link. The shape-count mismatch path formerly required
an isolated STEP restatement even for this empty shell. Any refusal of that probe
returns before unwritten_bodies is populated, so the appearance reporter falls
through to appearance.other. Prove this bounded case directly from stated shell
membership before probing: all shells must exist and explicitly have no members.
Missing shells and nonempty shells still require the guarded encoder probe. The
final total shape-count check still has to agree before committing any mapping.
This keeps the survivor's correspondence and records the omitted body for the
existing appearance.unwritable-body branch.

## Validation

cargo fmt --all passed. Cargo tests were not run, per the lane brief. CI must run
all three named assembly tests, including both stored variants and the four
unwritable-sibling combinations. The empty-shell fix is statically reviewed but
its effect on the switch's encoder path remains to be confirmed by those tests.
