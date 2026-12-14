# SolidWorks blend picks

For general conversion support, see [SolidWorks parts](sldprt.md).

Constant fillets and equal-distance chamfers with bounded generated-face edge
picks use the body rebuilt before the blend when their design input state has no
legacy edge geometry. Each pick must identify exactly one edge by its adjacent
generated faces and any stated end faces. Missing faces, missing edges and
ambiguous matches retain the original geometry with a named reason. Source edge
indexes cannot break a tie between replayed edges.

Generated-face edge picks require SolidCraft 0.53.0 or newer. Older targets keep
the original geometry with the existing version reason. Picks with stored input
edge samples continue to use those samples. Pinned, scoped and unsupported blend
treatments retain their existing checks; final-body edges are not substituted
for the blend's input edges.
