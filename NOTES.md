# Sheet-metal projection

The wall allowlist rejected `rule`. Rows::native retained the refusal in a
DESIGN projection diagnostic but discarded it from the fallback operation.
The writer then substituted its generic native-kind refusal. Fallback rows now
carry projection_reason and the writer uses that reason for feature status.

Wall rules map literal thickness, bend_radius and k_factor to base-sheet rule
operands. Contour rules must agree with the explicit thickness and radius;
their K-factor reaches the contour command. Edge flanges preserve rule thickness
and radius, check thickness against the base sheet, and refuse a stated K-factor
override because the edge-flange command cannot express one. Unknown rule fields
are refused by name. Other sheet kinds retain their existing named refusals.
No private file or design dimensions were used.

## Decode demand

For a single .f3d, decode_with_progress calls decode_unguarded with
DecodeDepth::Design. DecodeOptions uses DecodeDemand::at(depth), policy(), and
Strictness::default(). policy() uses ResourceLimits::desktop() with a 1 GiB
max_input_bytes override. The codec receives these options directly; the later
view/decode code does not independently request a deeper native pass.

cadmpeg CLI convert --full-decode requests the full decode path, whereas
Dutchman requests Design, not an explicit full-decode override. The CLI source
is not present in this worktree, so its exact depth enum and resource-policy
values were not verified here. Do not infer policy equivalence from the CLI
flag. This fix addresses projection after decoding, not decode demand.

## Validation

Synthetic coverage includes wall rule operands, flange rule operands and a
named unsupported rule field. Runtime checks require CI/buildq; no private
Fusion file has been replayed. The rule wire shape must also be checked against
the pinned cadmpeg decoder in CI.
