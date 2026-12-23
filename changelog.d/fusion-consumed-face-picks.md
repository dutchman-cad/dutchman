### History
- A Fusion Delete Face, or an Extrude that starts from several faces, is read when the file does not say which face was picked but the shapes stored before and after the step show it: exactly as many faces are gone as were picked. Where healing took neighbors away too, the Delete Face is given all of the removed faces. Any other count is still refused.
- A Delete Face of a whole cylindrical face, such as the wall of a round hole, stays in the history when the source states the face without a seam.
