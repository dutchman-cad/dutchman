### History

- Convert parts that keep only sketches of their history faster: checking the sketches no longer makes SolidCraft compute the final shape an extra time.
- Compute the kept steps and the final shape once instead of twice when the first step that can't be converted, and every step after it, only cuts or rounds.
