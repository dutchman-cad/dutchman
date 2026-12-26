### History
- Resolve fillet and chamfer edge picks from their adjacent face names even when end faces are named, using end faces to narrow ambiguous matches in the stored input state.
- Refuse such an edge when the endpoints stored with the pick lie elsewhere, and honor source name discriminators without treating them as edge numbers.
