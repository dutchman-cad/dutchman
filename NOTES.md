# Writer numeric-range investigation

The private reproduction was inspected locally; no source geometry, names, or values
are included here or in the tests.

The rejected SolidCraft field is a sketch feature's custom plane origin, first
coordinate (`features/*/plane/plane/origin/0`). It is a finite, extreme-magnitude
length, not an angle, count, or ordinary rounding error.

The saved cadmpeg CADIR report already contains exactly that value in
`model/sketches/*/placement/frame/origin/x`. The writer's sketch-plane mapper
copies the resolved origin unchanged; no unit conversion introduces the error.
The CADIR report also contains extreme decoded parameter values and native
`native/sldprt/feature_input_scalars/*/value` entries. For the SolidWorks owner:
record class = resolved sketch placement / feature input scalar; field = origin.x;
value class = finite extreme-magnitude floating-point length. The native record
byte offset and upstream decoding cause have not been established. Investigation
of native bytes belongs in cadmpeg.

Dutchman now rejects an excessive sketch-plane origin through its existing named
history-loss path. The container refuses excessive numeric document values and
parameter literals before serialization, including numeric slots that became
null when a NaN was converted to JSON. STEP measurements and mesh coordinates
are checked too. Refusal messages identify the numeric-range guard and offer a
next step without printing the value. Limits: lengths/scalars 1e9, angles and
counts 1e6; identity/reference integers are exempt from measurement bounds.
These deliberately generous limits protect the writer; they do not repair the
upstream decoded data or evaluate arbitrary parameter expressions.

Synthetic tests cover a decoded length parameter of 1e170, excessive sketch
origins, NaN coordinates, normal dimensions, counts, and angles. Targeted Rust
execution is deferred to buildq/CI if no machine is available; see lane report.
