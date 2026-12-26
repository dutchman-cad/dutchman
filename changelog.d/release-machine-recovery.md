### Docs

- Releases recover automatically from missing GitHub runners, including CI machine losses,
  with up to four attempts, checks every 15 minutes, and pauses between retries. Overtaken
  candidates and runs finished over 24 hours ago stay stopped, and new manual promotions
  record their tag to keep unrelated retries moving while protecting publication.
