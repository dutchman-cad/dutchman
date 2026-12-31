### History

- SolidWorks thin extrudes whose wall lies equally on both sides of the sketch now come over as editable steps. A thin wall on one side still comes over as its final shape.
- Flexible SolidWorks parts with a sweep that turns its section along the path, such as a spring, are now rebuilt in the shape the assembly gives them. In any other part such a sweep still comes over as its final shape, and the report says so: the shape is right, and the step will come over once SolidCraft builds it faster. The same holds for a twist with other settings, and for one whose direction or angle the finished shape cannot confirm.
- A thin extrude no longer takes the height of another feature whose dimension has the same name. The check against the original caught this before and left the thin extrude out.
