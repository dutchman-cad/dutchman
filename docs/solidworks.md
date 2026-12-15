# SolidWorks helix and Wrap history

See [SolidWorks conversion](sldprt.md) for geometry and history support.

A Helix/Spiral used as a later sweep's whole input path is consumed by that sweep.
Dutchman combines the path's placement, radius, pitch/height/turns, handedness and
start angle with the sweep's section and body operation into a SolidCraft coil.
The helix is listed as a helper used by the sweep, without a separate solid.
An unused helix is reference geometry not needed for the shape and does not stop
later history, even when its construction is unresolved.

The supported section is a single circular profile in a plane containing the
axis or perpendicular to the start path tangent, centered at the helix's stated
radius and start angle. A path-perpendicular circle is carried into an equivalent
axial ellipse using the existing coil profile-plane mapping. Twist, guide curves,
variable pitch, taper, partial paths and other incompatible sections keep the
original geometry with a named reason. Missing placement, radius and law values
are reported at the consuming sweep. Existing coil version checks still apply.

Wrap/emboss keeps the original geometry and reports that the SolidCraft writer
has no matching surface-wrap command. It is not supported yet.

Helix start operands use the design layer's `start` construction: `start.radius`
is tagged as a radius or diameter (halved to obtain the radius), and `start.angle`
is the angular offset in radians. The axis still requires `placement.resolved`;
an absent defining placement remains a named refusal.
