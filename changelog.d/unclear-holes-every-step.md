### History

- An emboss or deboss no longer fills a hole that its sketch doesn't state.
- A rolled-back step that can't be checked no longer ends the history: it is kept, and the report says it was not checked.
- Lofts and outside cuts no longer lose a hole or a kept part that their sketch doesn't state.
- An extrude of faces from several bodies that surround a hole together, such as two half rings,
  keeps the hole.
- A step whose holes can't be told is no longer taken as proven when a later step could hide the
  mistake. The same holds for overlapping loops and for the side of a thin wall around a hole.
