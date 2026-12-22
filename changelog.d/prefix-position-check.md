### History

- A partial history now stops with a reason when the rebuilt body lies entirely outside the
  original shape, even if a later feature that builds material could not be read. Before, an
  extrude that ran the wrong way could stay in the file as rebuilt.
- Features kept before a hole that could not be rebuilt are now compared with the original shape.
