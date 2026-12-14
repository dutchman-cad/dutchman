# SolidWorks history roots

Dutchman projects the main model timeline when a SolidWorks part also has separate
flat-pattern or cut-list trees. Side roots containing only structural nodes,
sketches, reference geometry or flat-pattern operations do not prevent the model
history from rebuilding. Their rows remain available for per-feature reporting;
unsupported operands still receive a named reason, and the final geometry remains
the fallback.

An additional root containing body-producing or unknown operations prevents
projection with a reason naming that root. Root names alone never establish that
a tree is safe to project alongside the model timeline.

See [SolidWorks conversion support](sldprt.md) for the supported features and
remaining limitations.
