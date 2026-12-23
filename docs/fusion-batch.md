# Test a folder of Fusion rebuild scripts in one go

Dutchman can write a script that rebuilds a part step by step in Autodesk Fusion. That output is
still being built and is off by default. This page is for someone who was given a folder of
such scripts and has Fusion. You do not need to install Dutchman.

The batch runner has been tested only against a stand-in for Fusion, not on Fusion itself. If
something here does not work, say what you saw.

## What you need

- Fusion, signed in.
- The folder of scripts you were given. These are programs that run with your own rights, so run
  only a folder from someone you trust. It may also hold `expected.json`, which describes the
  original parts.
- The file [`scripts/fusion-batch.py`](../scripts/fusion-batch.py).

## Run it

1. Save and close your own work. The runner does not touch designs that were already open, but
   Fusion is busy while it runs.
2. Make a new folder named `fusion-batch`, anywhere except inside the folder of scripts.
3. Copy `fusion-batch.py` into it.
4. In the same folder, make a text file named `fusion-batch.manifest` with this content:

   ```json
   {
     "autodeskProduct": "Fusion",
     "type": "script",
     "id": "5b0f4c1e-2d7a-4f53-9a57-7d0a2c6e9b41",
     "author": "",
     "description": { "": "Run a folder of rebuild scripts" },
     "version": "1.0.0",
     "supportedOS": "mac|windows",
     "editEnabled": true
   }
   ```

5. In Fusion, open the Design workspace, then **Utilities > Scripts and Add-Ins** (Shift+S).
6. Click **+**, choose **Script or add-in from device**, and pick the `fusion-batch` folder.
7. Run **fusion-batch** once, and pick the folder of scripts when it asks.
8. Leave Fusion alone until a box says the run finished.

Each script makes a new design, builds it, and writes a result file. The runner then closes that
design without saving. A script that fails does not stop the others.

## Stop and go on

Press **Cancel** in the progress box, or make an empty file named `stop` in the folder of
scripts. The run stops before the next script. A single script that is running cannot be
interrupted.

To go on, run **fusion-batch** again and pick the same folder. A script that already has a result
file for that exact script is skipped, also when its result was a failure. To run one again,
delete its file in `fusion-results`.

## Check the results

The folder of scripts now has a `fusion-results` folder:

- one `.result.json` file per script, and
- `summary.md`, which says how far each script got.

With Python 3 and a copy of Dutchman's `scripts` folder, compare them with the originals:

```sh
python3 scripts/fusion-batch-check.py FOLDER --expected FOLDER/expected.json
```

It prints a table. A design is `matching` only when every step was rebuilt, the finished shape
was not brought in, and the volume, area, box, center of mass, and body count all agree.

## Look through before sharing

Result files can hold your user name inside folder paths, mostly in the `error`, `reason`, and
`notes` text. `summary.md` and the table replace the paths they recognize, but do not rely on it.

1. Open `fusion-results` in a text editor that can search a folder.
2. Search for your user name, your computer name, `Users`, and `OneDrive`.
3. Replace what you find, then send only the `fusion-results` folder. Do not edit the `design`,
   `script_id`, or `steps[].id` values, or the check will not accept the result.

Do not send designs saved from Fusion. The runner saves none, and Fusion's own files can hold
your account and computer names.
