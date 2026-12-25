### Assemblies
- Give a mirror or pattern in an assembly the step of its own part. Before, where two parts had a step with the same name, the second part could repeat the step of the first and come out with a wrong shape.
- Compare every finished assembly that has a history with its original geometry, body by body. Before, one could be called verified without that comparison, although an extrude to or from a face had used the face of a part that touches its own. If the comparison can't run or finish, the result is not verified and says why.
- Report an assembly with a wrong body as incomplete, with exit code 3, and say so in the first line.
