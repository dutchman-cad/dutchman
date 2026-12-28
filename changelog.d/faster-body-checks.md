### History

- Large designs with bodies that no step names convert faster: the check that looks for bodies without a writable shape reads the design once instead of once for each body.
- The last check of a design with many steps runs on two SolidCraft processes where the memory allows it, and splitting a large design into its parts no longer writes out every stored shape.
- Fusion designs whose history stores large bodies convert faster: their stored shapes are measured on several processor cores.
