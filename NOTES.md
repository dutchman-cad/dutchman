# SolidCraft 0.62 compatibility review

Reviewed the supplied 0.62 release notes (0.61 to 0.62). This change adds the
newest target and template coverage only. Default 0.52, opens-in floor 0.18.2,
design writer format 23, all older targets and writer checks are retained.
SolidCraft itself saves design format 89 and drawings format 24.

## Changes that could affect writes or their verification

- Joint-origin plane ambiguity (#30817): no writer change required.
  Assembly::joints in crates/dutchman-solidcraft/src/assembly.rs writes both
  sides with occurrence IDs and snap(&frame); snap serializes type "frame",
  origin, z and x vectors. It never names a joint-origin plane, shared or
  otherwise. Native JointOrigin helpers in history/helpers.rs are omitted
  only when consumers have resolved frames; unresolved consumers stay refused.
  This remains the behavior for every target.
- Fillet Keep Edges defaults (#30567, #30771): Dutchman does not emit
  keep_edges; it writes legacy format 23, and the notes explicitly preserve
  earlier saved fillet behavior. Do not opt conversions into the new default.
  Verify representative fillet replays in CI.
- New or tightened refusals: failed boolean curve drops now stop the operation
  (#30691), a tapped hole wider than its part is refused (#30829), a whole-turn
  revolve about an axis square to a circle's plane is refused (#30555), and
  Tangent Plane rejects a non-point at argument (#29590). Keep existing
  mapping checks and original-geometry fallback; no refusal should be removed
  based solely on these notes.
- Kernel changes can alter verification: arithmetic/seams (#28458, #30797,
  #30832), thin extrude side (#30365), perpendicular constraints (#30892),
  profile area/centre (#29898), remote loft sections (#30288), analytic edges
  under nonuniform scaling (#30510), boolean topology after SMB reload
  (#30590), mirrored scaled bodies (#30550), offset scaled spheres (#30660),
  circular-pattern Join (#30185), and sketch expression positions (#30692).
  Retain geometric checks and all golden expectations. Designs saved by 0.61
  rebuild affected features once on first open; that can increase runtime.
- STEP/import behavior and tolerances change (#30063, #30287, #30664,
  #30035, #23218, #30718, #27452); these touch imported fallback geometry
  and names and need round-trip coverage, not writer schema changes.
- Drawing format 24, dimension text sizes (#30687), line colors (#18991),
  parts-list quantity/missing values (#30863, #30871), dimension extraction
  (#30807, #30739), view placement (#30741), curved breaks (#30740),
  deterministic PDF (#30867) and view-edit exclusions (#30851) can change
  drawing output. SolidCraft's drawing commands own serialization; Dutchman
  does not write a format-24 drawing payload.
- Scale accepts object coordinates (#30825), To/From Object follows sketch
  points (#29917), and construction-plane redefinition (#30712, #30789)
  affect upstream command/evaluation behavior. No new command arguments are
  introduced here. Sheet-metal built-in steel rule resolution (#30833) and
  stored parameter unit fixes (#30752) may change rebuilt results.
- Save/recovery/export changes (#30508, #30820, #26915, #30835, #30615),
  mesh export (#30715), linked script configuration (#30678), and split-file
  handling (#30324, #30597, #30337, #30724) merit integration attention.
  Dutchman does not enable automatic sibling exports or change size limits.

## Candidates for relaxing refusals later (not implemented)

Release claims are candidates for synthetic reproduction and equivalence tests,
not proof that Dutchman's exact refused case is now supported.

- Sheet-metal inside return flanges: symmetric corners and flush base cuts
  (#30546); review current flange/corner restrictions. No gate relaxed here.
- Curvature and difficult blends: G2 foot rounds (#28905), tangent chains
  (#30079, #30952), boss bases (#30516), cone pocket rims (#30686),
  short-face overflow (#30567), seam-end extension (#30477), closed cavities
  (#30827), and rounds between rounds (#30699). Existing G2 and selection
  refusals remain. G2 speedup (#30494) alone adds no capability.
- Shell beyond rim chamfers (#30700), difficult chamfers (#30778),
  four-sided pyramid drafts (#30295), thickened circle/rectangle lofts
  (#30479), multi-seam surface blends (#24567), remote fill surfaces
  (#30233), and multi-rail spline/ellipse loft walls (#27846).
- Tangent cylinder/sphere booleans (#30436), rounded through cuts at grooves
  (#30694), touching revolved cuts (#30214), point-touch sheet booleans
  (#27693), and twisted ruled-face cuts (#30639).
- Offset modeled thread faces (#30690, #29873), thread clearance (#28937),
  pipe corners after arcs (#30680), analytic closed-path sweeps (#30761),
  cylindrical emboss (#30767, #30788, #30743), and sliver-hole extrusion
  (#30067).
- Mesh reconstruction of slivers (#30276), mesh reduction (#31007),
  body-pattern to component-pattern conversion (#30962), and more capable
  geometry repair (#25811). None authorize a new mapping in this patch.

## Validation limits

scripts/solidcraft-window.sh --print was attempted, but DNS resolution of the
GitHub release feed failed. The existing lower window bound is retained rather
than inventing release dates. CI's dynamic newest matrix entry now resolves
0.62 and retains the separate 0.18.2 floor job. Cargo compilation and round trips
are intentionally left to CI, per the brief.
