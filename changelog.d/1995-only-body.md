### History

- A Fusion join, cut, or intersect whose target body can't be identified, or can't be checked against a stored state, now uses the only body the part has, and stays only when the finished shape matches the original. Otherwise the history stops before it, and an earlier step stays only when its body already matches the original.
- A first join that doesn't state its target no longer keeps a wrong body in a component beside others.
