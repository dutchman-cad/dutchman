# Assembly appearance and sketch ownership

- `saved_wire_edges_keep_the_solid_appearance_in_each_placement`: retained STEP product metadata can separate the product id from its display name. Keep matching source id/name pairs together when naming a component restatement, so default body appearance correspondence follows the component name.
- `saved_wire_edges_keep_the_solid_bodys_original_name`: the same name normalization preserves the original component product name in both STEP fields. Distinct explicit display labels remain intact.
- `an_unwritable_sibling_keeps_the_written_bodys_appearance`: the surviving body's default name uses that same product name normalization; unwritable-body correspondence and reporting remain unchanged.
- `a_sketch_a_component_owns_is_written_once_under_it_and_the_rest_stay_at_the_root`: the fixture edited the removed product sketch list and sent a newly added unused sketch through a partial legacy adapter, which drops unused sketches in histories. State the ownership by moving the first sketch's feature to the component timeline and append the third sketch and its owning feature directly to the root design timeline.
- `solidcraft_replays_an_assembly_whose_sketch_sits_under_its_component`: shares the preceding synthetic input; receives the same design-layer fixture repair.

All five integration test expectations remain unchanged. CI must verify the fixes, including SolidCraft replay; no cargo build or tests run in this lane.
