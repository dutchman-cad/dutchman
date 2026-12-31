### History

- A Solid Edge part that starts from a part copy can keep its later features editable when the
  copied part's file is beside it or in the search folders. Dutchman uses that file's body only
  when the rebuilt part matches the stored one.
- A mirrored part copy is rebuilt as the linked body, a Mirror about the copy's plane, and a
  Remove of the unmirrored body, so later features work on the correct hand.
- Construction bodies in the linked file no longer hide which body was copied: the one design body
  is used, even when the linked file hides it.
- When the linked file is missing, has changed since the copy, or holds several design bodies, or
  the part does not state where the copy goes, the history report now says so.
