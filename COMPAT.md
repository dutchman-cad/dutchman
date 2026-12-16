Yes: this branch accepts electronics PR #255 output as is when negotiated by Dutchman.

The option is --accept-model, advertised in read_options.accept_model.values. Of #255's sldprt, iges and parasolid_text values, Dutchman requests only sldprt. STEP stays implied (no format key). Native entries use {id,file,format}, with model-N.sldprt names and unchanged placements and bytes. A synthetic package test mirrors that shape using the existing cadmpeg-authored SolidWorks fixture.

No protocol mismatch. IGES and standalone Parasolid text are not requested because Dutchman has no usable reader; forced entries become named losses. SAT remains accepted by the package reader but is never offered. Detection by signature stays in electronics; validation and native decoding stay in cadmpeg. Signature-only SolidWorks candidates that cannot decode produce losses for their parts while preserving the board. Actual Altium embedding coverage still needs the CC0 boards requested by #255.
