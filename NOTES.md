# cadmpeg main pin update

Move all four workspace cadmpeg git dependencies and all cadmpeg lock sources from
`5f5928f3348de97b74fa18ac789db7a1385a3fad` to
`e8ca1478834094d98ecc2c088d5168d3ef36eba5` (including SolidWorks fixes
#3461, #3462, #3466 and #3471). No branch dependency is introduced.

## IR review and handling

Reviewed `git diff 5f5928f3 e8ca1478834094d98ecc2c088d5168d3ef36eba5 --
crates/cadmpeg-ir crates/cadmpeg/src` in the supplied cadmpeg checkout.

- `SheetMetalKind::AttachedPlate` adds profile, thickness, side and ordered
  attachment operands. Dutchman's JSON design-history projection explicitly
  refuses it with the existing attachment/thickness-side/correspondence reason.
- `SheetMetalKind::AttachedBend` adds plate identity, ordered attachment, inside
  radius, relief and transition operands. Explicitly refused with a named
  correspondence reason; it is not treated as a neutral line bend.
- `SheetMetalKind::UnchangedCorner` adds a preceding bend identity. Explicitly
  refused until that correspondence is supported; it must not silently disappear
  when its preceding bend has not been mapped.
- `AttachedRelief`, `AttachedReliefForm::StyleDefault` and
  `TransitionForm::StyleDefault` are new operand types for attached bends.
  Their fields stay in the source IR; the containing operation is refused rather
  than approximated. No existing record gains a required field.
- Normalization and validation now walk the attached operands, check their
  sheet-metal references and dimensions, and constrain plate/bend/corner
  correspondence. Picked-chain validation also rejects incomplete edge chains.
  Dutchman uses the upstream implementation; no local validator is duplicated.
- `ModelSurfaceEvaluator::{new,surface,point,partials}` is an additive reusable
  evaluator backed by internal surface lookup selection. Existing public
  point/partial evaluation signatures remain compatible; no call-site change.
- `BlendSurfacePayload::set_radius` is additive; existing construction remains
  compatible. Rational evaluation skips exhausted constant tracking, and cached
  surface point evaluation only requests normals when needed. These are upstream
  implementation fixes; no Dutchman API adaptation is required.
- The IR JSON schema expands for the new sheet-metal types. No Dutchman report
  schema fields change. cadmpeg CLI changes add surface-distance measurement and
  digest-free check loading; Dutchman does not use that binary's private APIs.

Dutchman has no direct typed `SheetMetalKind` matches or construction sites.
Its design-history JSON projection now handles each new kind explicitly, using
its existing native-feature reporting and geometry fallback. Existing tests and
expectations are untouched; this pin update does not enable new history mapping.

## Validation

- `cargo fmt --all --check`: passed.
- Pin consistency and diff whitespace checks: passed (four workspace dependencies,
  23 locked packages).
- `python3 scripts/changelog.py check`: passed after correcting the fragment heading.
- Compilation and tests: left to GitHub CI, as required by this lane brief;
  no cargo build, update or test was run.
