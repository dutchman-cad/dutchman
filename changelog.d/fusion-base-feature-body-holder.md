### History

- A Fusion component that holds other components keeps its editable steps when its timeline also
  lists their Base Features. A Base Feature now goes to the component that holds its body; before,
  it was replayed with the outer component, one body too many, and every step of that part was
  lost.
- Fillets, chamfers, face offsets and deleted faces that work only on such a body go to the same
  component. Before, the outer component stopped at the first of them, and the inner one refused
  it.
- An Extrude on such a body goes there too, with its sketch, when the stored bodies show exactly
  where the sketch lies. The sketch is moved along when the component was placed elsewhere
  afterwards. Before, the step was lost.
