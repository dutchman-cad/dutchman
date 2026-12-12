Historical face recovery

Implemented projection of the complete historical_faces operand retained as JSON in
native design profile picks, including the original state, ordered faces and native
fallback strings. Recovery annotations edited through the history view are carried
back into design source_settings and projected onto source_properties for assembly
slicing. The existing assembly regression and all its expected values are unchanged.

Unverified: compilation, the assembly regression, and the new native operand unit
test require GitHub CI. No cargo builds or tests were run, as required by this lane.
The typed resolved-face path still uses its existing input-topology membership proof;
this change addresses the native historical profile representation used by the fixture.
