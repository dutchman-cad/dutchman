### History

- A cut from an open profile now runs an arc's end on along its circle, as Solid Edge does, not
  straight along the tangent. An arc whose circle never leaves the part is refused. The part is
  measured on the replay before that is decided, for revolved cuts too.
- A closed corner is taken back when the history stops before it, and the report says when its body
  could not be compared.
- A round or a chamfer finds a picked arc edge also when the rebuilt edge runs past its ends.
