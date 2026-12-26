### History

- Extrudes that start or end on a planar face as it was after an earlier feature can now
  convert, even if the face is gone by then: its plane must be known and parallel to the
  sketch, and a start must have no offset from the face.
- The same now works for a face pinned to a later step of the same timeline, when the design
  records the face's plane and the stored state agrees. The report says that the extrude does
  not follow the later step.
- Both also work when the earlier or later feature belongs to another part on the same
  timeline, as long as the stored states show that nothing in between changed the
  extrude's own part.
