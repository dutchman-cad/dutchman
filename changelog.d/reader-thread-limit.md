### cadmpeg

- Designs with many stored states take much less memory on computers with many cores: the CAD
  reader uses at most four threads instead of one for every core. Set `CADMPEG_THREADS` to choose
  another limit.
