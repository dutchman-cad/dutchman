### History

- Some Onshape extrudes, revolves, fillets, and chamfers could be rebuilt without an option that changes their shape, such as a start offset or smooth fillet corners. Such a step now keeps its original shape, and the report says why.
- A SolidWorks rectangle whose corners were read out of order is put back in order when its relations state it, and otherwise stops the history instead of being rebuilt as two triangles.
- A partial history now stops when the rebuilt body lies entirely outside the original shape, even if a later step could not be read, and features kept before an unread hole are compared with the original.
