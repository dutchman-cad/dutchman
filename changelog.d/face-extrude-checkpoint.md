### History

- We check earlier face extrusions on imported bases against their own stored results, keeping the original geometry with a reason when equality cannot be proved.
- We recover matching opposite end faces, rings, split edges and extrusion chains only when each feature passes its own result check.
