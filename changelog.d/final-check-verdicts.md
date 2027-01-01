### Reports

- A design that loses a step when we open the finished file is reported as partial, no longer as
  verified, and a message about a step that doesn't rebuild no longer suggests a longer time limit.
- Missing geometry is also found in a design with a frozen step, and stays in the report when
  another part of the same name is whole.
- An imported shape that SolidCraft refuses, and that is therefore left out, gives exit code 3. The
  report also says when SolidCraft gave no full list of edges off their faces.
