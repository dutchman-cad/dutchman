### History

- A step that deletes faces of several bodies is now rebuilt as one delete-face feature for each body.
- Deleted faces are now checked against the body SolidCraft rebuilds. When two faces fit, the step stops and the report names both instead of deleting whichever lies at the point.
- A deleted flat face that an earlier step split or merged is now found again by its plane, when only one face can be meant.
