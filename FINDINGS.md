# RailCore base-body face investigation

Status: blocked on buildq worker availability. No geometry conclusion is established.

The required build/conversion job, `1796426196.746273-f7c1cc39`, was submitted but was not placed on a host. The client reported:

```
cl-buildq: job 1796426196.746273-f7c1cc39 not placed on any host after 602s; released slot 4 (the job stays queued in buildq)
```

The queue's worker explanation is preserved in `.lane/job1.log`. A separate light CLI-help job, `1796426663.588423-a0c689c3`, is also queued; its client log is `.lane/help-job.log`.

## Commands submitted

From this worktree:

```sh
/var/home/ray/builds/convert-lead/cl-buildq run dutchman /var/home/ray/builds/worktrees/rc830-basebody --work --output out --max-runtime 90min --needs /var/home/ray/builds/solidcraft-releases/0.54.1 --needs /var/home/ray/Documents/GitHub/railcore-f3z -- bash .lane/job1.sh
```

`.lane/job1.sh` contains the requested build and conversion:

```sh
cargo build --locked -j 3 --release -p dutchman
F="$HOME/Documents/GitHub/railcore-f3z/RailCore II 300ZL - Nov 2019.f3z"
"${CARGO_TARGET_DIR:-target}/release/dutchman" convert "$F" -o out/rc.sc --json --quiet --yes > out/rc.json
```

It then locates the release's `solidcraft-cli`, captures help, unpacks `out/rc.sc` to `out/unpacked`, and extracts the report history to `out/history.json`.

The independent help job was submitted with:

```sh
/var/home/ray/builds/convert-lead/cl-buildq run dutchman /var/home/ray/builds/worktrees/rc830-basebody --work --light --output .lane/help --max-runtime 10min --needs /var/home/ray/builds/solidcraft-releases/0.54.1 -- bash .lane/help.sh
```

## Evidence still required

No `out/` conversion or measurement evidence was returned before this report. The component and report ordinals have not been identified from generated output. The imported STEP, post-Chamfer1, and post-Extrude1 faces have not been measured. No face areas, edge lists, or tangent-cut behavior are asserted here.

To resolve the question, obtain the queued conversion output, identify the component and its Base Feature1 blob, then evaluate the base, Chamfer1, Extrude1, and pre-830 states with the release CLI. Record the planar face area and each boundary edge's kind and endpoints at every stage. Repository replay code uses `timeline.roll_to`, `document.inspect`, `model.faces`, and `model.edges`; CLI help must confirm their supported invocation. Only those observations can distinguish STEP import/healing from chamfer or tangent-cut behavior.

No production code was changed. No cargo or conversions ran directly on this host. No tests ran, and no commits, pushes, or GitHub operations were performed.
