# RailCore II 300ZL: why rows 830-837 are refused

Component `aea10a2b-f9ef-4afa-8aff-f4f3f27c8473` (report rows 826-838). Measurements are in mm, read
from the saved Fusion BREPs in the public RailCore II 300ZL f3z (CC BY-SA 4.0) and from a
`dutchman convert --json` report.

## The saved STEP is from another component

`b0.step`, taken as this component's Base Feature1, is not: its body spans 15 x 37.2 x 15 mm
(14 faces, total area 1691 mm2). The faces here lie at x 140..185, y -196.5, z -207.7..-162.7.
The report has many features named Base Feature1, and the extraction took the first. So the
imported STEP, and the rebuilt bodies after Chamfer1 and Extrude1, have not been measured.

## Row 830: the source face

Blob `BREP.3a4fa685-eff9-413c-8652-71b0c1275bdc.smb`, a one-face body, plane y=-196.5, area
1124.058082 (the report's figure), 10 edges:

| # | edge | from (x, z) | to (x, z) | length |
|---|---|---|---|---|
| a | arc r7.5, center (177.5, -200.179) | 185, -200.179 | 177.5, -207.679 | 11.781 |
| b | line | 185, -200.179 | 185, -162.679 | 37.5 |
| c | line | 177.5, -162.679 | 185, -162.679 | 7.5 |
| d | line | 169.808, -162.679 | 177.5, -162.679 | 7.692 |
| e | line | 169.808, -162.679 | 169.808, -187.679 | 25 |
| f | arc r5, center (164.808, -187.679) | 164.808, -192.679 | 169.808, -187.679 | 7.854 |
| g | line | 164.808, -192.679 | 140, -192.679 | 24.808 |
| h | line | 140, -200.179 | 140, -192.679 | 7.5 |
| i | line (report's "edge 0") | 140, -207.679 | 140, -200.179 | 7.5 |
| j | line | 140, -207.679 | 177.5, -207.679 | 37.5 |

The same blob holds the same outline with 8 edges (c+d one 15.192 line, h+i one 15 line), also at
1124.058082, both as a one-face body and on larger bodies. The two extra vertices are where r5
circles on that plane, centers (135, -200.179) and (177.5, -157.679), touch the outline.

## Row 830: the rebuilt face

Area 1124.0581, 6 edges named after it. The report printed only four:

| edge | from (x, z) | to (x, z) | reported length | source |
|---|---|---|---|---|
| line | 185, -200.179 | 185, -162.679 | 37.5 | b |
| curve | 185, -200.179 | 177.5, -207.679 | 11.7051 | a (measured below the exact 11.781) |
| line | 140, -207.679 | 177.5, -207.679 | 37.5 | j |
| line | 169.808, -162.679 | 169.808, -187.679 | 25 | e |

The other two are in no output. `not_found` in
`crates/dutchman-solidcraft/src/history/face_profile.rs` held the full list (`named`) and cut it
to four.

## What that shows

- The outline needs 8 separate carriers (6 straight runs, 2 arcs). Four are listed; the 2
  remaining named edges cannot cover the other 4 (c+d, f, g, h+i). The refusal is therefore not
  caused by the split at edge i alone.
- "Edge 0 has no match" can be an artifact: the search compared each source piece with each
  rebuilt edge, so a 7.5 piece never matched an unsplit 15 line. The proof itself (`bounds`) joins
  straight runs first.
- No mirrored corner: the arc at x 177.5..185 is source edge a and matches. The 7.5 at x=140 is
  only a split vertex on a straight side, not a 7.5 x 7.5 corner.
- The equal area (equal to the exact source area) points to the same outline, with two of its
  edges not carrying the face's name in `model.edges`, so the name filter in `prove_selected`
  drops them. This is an inference: it has not been observed.

| hypothesis | verdict |
|---|---|
| (a) imported STEP face already differs | not tested: the saved STEP is the wrong one |
| (b) Chamfer1 or Extrude1 rebuilds another boundary | not tested; the equal area argues against it |
| (c) matcher treats equal edges as different | true for the reported edge i if h+i is among the unlisted edges; does not by itself explain 6 edges |

## Rows 834 and 837: consequences of row 830

- Row 837: 1084.788174, 10 edges: plane y=-221.5; the 8-edge outline plus circles r2.5 at
  (150, -200.179) and (177.5, -172.679).
- Row 834: 19.635, 1 edge: a circle r2.5 on plane y=-216.5, at one of those two centers, 5 mm in
  from y=-221.5.
- The saved bodies show a 25 mm block from y=-196.5 to y=-221.5 on this outline, which is where
  plane y=-221.5 comes from. Extrude2 is blocked, so nothing rebuilt before rows 834 and 837 is
  expected to lie on either plane.

## Cause and owner

The cause is not yet established. What is established: rows 834 and 837 follow from row 830; the
source outline is read consistently with the saved BREP; and the rebuilt face reports too few
edges to bound its outline although its area is exact. The next owner is the Dutchman matcher:
`not_found` now lists up to 16 rebuilt edges and skips source pieces of a whole line, so the next
conversion shows which two edges SolidCraft attributes to the face. If they leave outline edges
out, compare all `model.edges` rows of that body on y=-196.5 with their names: edges present under
other names point to the name filter in `prove_selected` or to SolidCraft's edge naming; edges
absent or different point to SolidCraft's rebuild. Nothing here points to the cadmpeg reader.

## Boundary collection fix

The replay reader in `verify.rs::edge_fields` retains every `model.edges` row, including
rows without a name (stored as an empty string). The loss happens in
`face_profile.rs::prove_selected`: it selected only edges whose pipe-separated name
contained the candidate face name. Names do not establish complete face adjacency.
The refusal diagnostic repeated the same filter.

Planar proofs and their diagnostics now include every body edge whose start, midpoint,
and end lie on the candidate plane, regardless of its name, together with all previously
named edges. The exact boundary comparison and collinear partition joining remain.
Extra coplanar edges cause a conservative refusal; without an adjacency report they
cannot safely be discarded. Cylindrical proofs keep their existing name and seam rules.
A synthetic split-square regression assigns its rebuilt sides to the face, an imported
base feature, no name, and a chamfer; the old selection is open and the new proof succeeds.
Removing a side or adding an interior coplanar edge is still refused.

Validation and before/after rows: the single buildq job is recorded in
`.lane/validation.log`. Before: row 830 is refused with six rebuilt edges despite equal
1124.0581 mm2 area; rows 834 and 837 are refused downstream as described above.


### Validation result

Buildq job 1796450556.051456-d15dd604 ran on aurora and exited 137 after 366 seconds.
Clippy passed (`EXIT_CLIPPY=0`); all 26 face-profile unit tests passed
(`EXIT_TEST=0`), including the inherited/unnamed edge regression.
The format check reported only a wrapping difference in the new test
(`EXIT_FMT=1`); the exact suggested wrapping was applied locally afterward.
The release build was killed by systemd-oomd because all builds on the worker
together were short of memory, not because this job hit its own 36G cap.
There was no `EXIT_BUILD`: the worker terminated the job before the shell could
print it. Conversion therefore did not run; after rows 826–838 and mapped/total
counts are unavailable. No second job was queued. The RailCore outcome remains
unverified, including whether extra coplanar edges trigger the conservative refusal.
A release build, conversion, and final formatting check remain to be run.
