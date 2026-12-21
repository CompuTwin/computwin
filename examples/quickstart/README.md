# Run the interactive examples locally

Use [the nine demos](https://computwin.org/examples/) to explore a decision.
Each command here builds a fresh, checked graph on your machine. The
[walkthroughs and prompts](https://computwin.org/computwin/learning/runnable-examples/)
give you an expected result and a second experiment. Use Python 3.9 or later
with the standard library and CompuTwin 0.2.0-preview.2 or later.

## Pick your installation

On Apple Silicon with macOS 14 or later, install the CLI with Homebrew.
If you already have the preview, [upgrade it](https://computwin.org/computwin/learning/setup/#upgrade-the-preview).

```sh
brew install computwin/tap/computwin
ct="$(brew --prefix computwin)"
run="$ct/share/computwin/examples/quickstart/run.py"
python3 "$run" board --socket 1
```

From the root of the examples ZIP or the source tree, use the same runner
with a matching `computwin` on your PATH. You can set `COMPUTWIN_BIN` to the
absolute path of a specific executable. The Homebrew runner otherwise
prefers the adjacent installed executable.

```sh
run=examples/quickstart/run.py
python3 "$run" board --socket 1
```

## Choose a task

Keep the same terminal and replace the arguments after `"$run"`. Run
`python3 "$run" --help` or use `--help` after a case for its options.

| Arguments | Decision |
| --- | --- |
| `board --socket 1` | Trace the request and reply. Check the wrong channel. |
| `mesh --bank 65` | Verify five hops from core 0, then try bank 0. |
| `kernel --stride 34` | Compare modeled bank conflicts for 32, 33 and 34 words. |
| `numa` | Compare 70 balanced layouts. Repeat with `--interleaved`. |
| `signal` | Distinguish a rack power loss from a board regulator failure. |
| `shared --cable-mm 7000` | Compare three independent queries after editing a temporary copy. |
| `inference --tokens 8192` | Estimate memory per GPU for the 405B workload. |
| `training --group-size 8` | Keep tensor-parallel groups within each rack's NVLink domain. |
| `outage --row 0 --free03 32 --free05 32` | Reassign eight complete groups after losing Rack 04. |

Add `--json` after any case for a single object with `example`, `result` and
`models`. Each model includes the full `graph` path, `model_id`, local
`snapshot`, verification method and warning names. Share the complete graph
directory, including its trust files. Keep source files for checks that
require replay. Delete the temporary directories when finished.

## Check a decision

```sh
python3 "$run" outage --row 1 --free03 24 --free05 40 --json
```

Expect three groups on Rack 03 and five on Rack 05. Row numbers start at
zero, rack labels at one. The runner checks each logical GPU-to-switch
connection and compares the physical failure with the inventory. Supplied free
counts are scenario inputs. It does not contact a scheduler. With 31 and
33 slots it must exit unsuccessfully without emitting a plan. Run
`python3 "$(dirname "$run")/test_placement.py"` to test every capacity pair.

The runner verifies a frozen target session for each model. It rejects
incomplete pages, failed checks and mismatched model IDs. The Rubin example
also uses the exact design sources when the sealed graph alone cannot
replay every reachability check. Inspect warnings before applying a result.
Performance estimates and placements still need validation on the target.
