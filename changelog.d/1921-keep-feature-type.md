### Reports

- A step that stops because one of its edges, faces, bodies, or profiles could not be read now still says what it is. The JSON report adds the step's kind and the values the source states, such as a fillet's radius, beside the reason.
- `dutchman inspect` names the kind of such a step, and `--verbose` lists its values.
