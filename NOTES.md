# Typed Solid Edge extrusion projection

The rejection was in design_history/ops.rs: operation_of rejected every apply Boolean carrying targets, before the extrusion could reach the history mapper. Named whole-sketch picks, profile_normal direction, profile_plane origin and blind spans already project correctly; extent.rs and body.rs require no changes.

Extrusions now special-case a solid join with unread input targets as new_body when no earlier feature in the same component could have produced a body and no cached input body exists. Sketches and datums can precede it. Unknown operations conservatively count as possible body producers. Earlier bodies produce an explicit “unread join targets” projection loss, rather than an unexplained native fallback. Other target shapes retain their existing refusals. Existing writer/version checks and geometry fallback remain in place.

Synthetic source unit tests cover an explicit sketch followed by this first solid, checking profile, direction, origin, span and new_body output. Refusal tests cover both a preceding solid extrusion and an unknown native operation.

Validation: cargo fmt --all passed. The targeted buildq command (cargo test -p dutchman-core unread_join_targets) was refused by the public-code CI policy, which requires draft GitHub CI. No Rust compilation or tests ran locally; the targeted tests and normal CI checks remain to run.
