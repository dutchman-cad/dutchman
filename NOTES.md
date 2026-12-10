# Ring singles lane

All changes are uncommitted. No compilation or tests were run: this lane's brief forbids execution here. CI must run the nine history tests and the new core unit tests.

Per-test disposition (code review only; no passing results claimed):

- freecad_periodic_spline_recipes_keep_their_history: Sketch::curve had no NURBS arm; project the validated typed PcurveNurbs without changing knots, poles, or periodicity. Native reader path bypasses the legacy adapter. CI must confirm both N04 fixtures.
- booleans_map_target_tools_operation_and_retention: ordinary combine encoding and projection are already present at this head. Added a full projector unit test for operands and both retention modes; no speculative production Boolean change. CI must confirm whether the earlier CI failure is already repaired at this head.
- a_boolean_whose_operands_keep_a_native_member_per_body_maps_those_bodies: legacy_body::selection now encodes resolved_set members by their body identity, preserving input selections; the existing combine projector handles both operands.
- split_through_all_cuts_match_the_symmetric_volume: encode the symmetric through-all legacy extent as between two ThroughAll limits. The existing projector preserves both ends and the writer performs its existing split/version checks.
- through_all_cuts_require_a_body_before_the_cut_in_ordinal_order: same adapter repair; no earlier-body, ordinal, generated-body, or version gate changed. Negative cases still reach the writer's earlier-body refusal.
- pasted_copies_are_imported_where_the_paste_stands_in_the_timeline: encode insert_bodies as stored geometry and carry the feature's stated output bodies at that timeline position, like stored_geometry.
- every_non_angle_revolve_end_has_a_specific_refusal: encode unread, native source limit names and face limits instead of dropping the operation. Project them only as refusal ends; offsets remain available for the existing specific offset refusal. Non-angle symmetric ends use a one-sided refusal carrier because typed symmetric spans only carry amounts; they never produce geometry.
- surface_revolves_of_open_curve_chains_take_them_as_curves: encode sketch-entity selections; project their owning sketch/carrier and preserve entity identities instead of expanding to the whole sketch.
- unresolved_revolve_inputs_name_the_missing_operand: retain unread profile selections and omitted axis/span operands; project unresolved construction with the missing operand name for the existing writer refusal.

Shared helper changes are limited to typed sketch NURBS curves, sketch-entity profile selection (including rejection of mixed curve/region picks), and revolve construction/limit projection. No other feature-family adapter is changed. Core source unit tests cover curve validation, selected entities/carrier, unresolved construction, Boolean projection, and refusal ends. Adapter tests cover typed deserialization of unresolved revolves and through-all cuts. Existing test expectations and writer checks are unchanged.

Checks: cargo fmt --all completed; cargo fmt --all --check passed after formatting the added adapter test. git diff --check passed. python3 scripts/changelog.py check passed. No buildq job was submitted; no compilation, unit tests, or history tests ran. Guide and changelog describe the production projection changes. All nine listed history tests remain to be verified by CI, including the ordinary Boolean case already supported at this head.
