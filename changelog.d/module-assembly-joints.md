### Command line and install

- The `assembly.json` that `dutchman module export` writes for an assembly now lists its joints in
  `joint_list`: what each one joins, its type, its frame on both sides, where it is now, its limits,
  and whether it is suppressed. `grounded` has the instances fixed to the ground. A joint we can't
  state exactly stays in the list as `unread` with the reason.
