### History

- Keep a threaded hole from a Fusion design at the size its thread gave it, even when later steps
  cut the hole's wall away. The hole could come out too wide with nothing in the report. A coarse
  thread's hole is now resized when the design's stored states prove the new size, and otherwise
  the history stops before the thread and says why.
- Leave out the "0 mm" size step before a thread whose cylinder already has the right size.
