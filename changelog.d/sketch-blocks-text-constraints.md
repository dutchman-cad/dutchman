### History

- A sketch block that stays on the sketch's origin converts again, and a block nested in a
  moved block is refused when its constraints hold it to the origin or an axis it moves off.
- Sketch text with other curves is read the same whether a step picks the sketch or the
  feature that holds it.
- Sketch constraints are no longer lost when they spell their sketch's id differently, and an
  empty construction circle whose dimension states a size is reported instead of left out.
