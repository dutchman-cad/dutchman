Fusion patterns that use the Adjust compute option used to stop the editable history. Many of them now convert. The same goes for the Optimized option, which is read as Adjust.

## What changes for you

- **The pattern stays a pattern** when nothing about its seeds depends on the model around them: extrusions of stated length, revolutions of stated angle, primitives, and holes of stated depth or through everything. This covers rectangular and circular patterns.
- **Other extrusions that join or cut are rebuilt copy by copy.** Each copy becomes its own sketch and extrusion. A cut through everything stays one. An end at a plane, a flat face or the next face becomes the distance measured where that copy lands.
- **Skipped positions work** for rectangular patterns with this option when the seeds are extrusions that join or cut. They are rebuilt copy by copy too.
- **The report says when copies were rebuilt**, with code `design-history/pattern-copies`. The copied sketches have no constraints or dimensions, and later changes to the seed or to the pattern's count or spacing don't change the copies.

## What still stops the history

The original geometry is kept, and the report names the reason, when:

- no single flat face covers a copy's whole profile, or another face is in the way of part of it;
- the file doesn't store the model a copy has to be measured in;
- copies that end at the next face overlap or point different ways;
- a hole starts on a face that its copies would leave;
- the seed is another kind of step whose copies can differ, or the pattern would become more than 200 steps.

A later pattern or mirror of a pattern rebuilt copy by copy is not supported yet.

Patterns with identical copies convert as before.

## Tests

Synthetic tests, built in code, cover rectangular and circular patterns of both kinds, each end type, skipped positions, two seeds in one pattern, bound parameters and the refusals. The existing refusal test is updated. The code has not been compiled and the tests have not been run yet.
