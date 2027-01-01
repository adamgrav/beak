# Comparing three local builds of Beak on macOS

Use an Apple silicon Mac on macOS 15 or newer with a spare, unlocked desktop.
**The trials bring windows forward and can take keyboard focus.** Do not run
them on a desktop someone is using. Stop on a lock, a failed timing check or
unexpected input. Keep separate series for each machine, display and scale.

## Released Rust and two Blood revisions

The RC1 comparison uses the Rust 0.1.12 release at `dfdc258`, Blood 0.0.28
at `7d82f9c`, and the selected candidate. For the unoptimized 0.0.29
control use `ecb6543` in place of HEAD and omit `--rc1`. Run the following in a Blood
checkout with the Rust release in its Git history. Set `rust` to that
checkout or another local clone containing the release tag. The build Mac
needs Apple silicon, Xcode, Python 3.9 or later and the locked Nix and Cargo
dependencies in its local caches.

```sh
lab=$(mktemp -d)
scripts="$PWD/scripts/comparison"
candidate=$(git rev-parse HEAD)
python3 "$scripts/build.py" "$lab" rust "$rust"
python3 "$scripts/build.py" "$lab" blood "$PWD" --revision 7d82f9c
python3 "$scripts/build.py" "$lab" blood-next "$PWD" --revision "$candidate" --rc1
python3 "$scripts/portable.py" "$lab" "$lab/stage" --candidates
python3 "$scripts/observer.py" "$lab/stage"
python3 "$scripts/first_key.py" "$lab/stage" --build
python3 "$scripts/stress.py" "$lab/stage" --build
```

Each Blood checkout needs a separate compiler database. The build script
creates one per executable. `--rc1` uses the private entry point. Its
recovery files must appear under the disposable home's RC1 profile.
The ordinary state directory and updater receipt must stay empty. RC1
does not acknowledge an update. For a series containing RC1, the parent
skips polling for the updater file for all three builds and drops
`ready_ms`. The drawable, focus and window clocks are unchanged.

In a private copy of `stage` on a dedicated test desktop, run the three
series separately.

```sh
python3 -B tools/run.py . start --names rust blood blood-next --cases start --rounds 12 --window-samples --repeat-start --stop-on-error
python3 -B tools/run.py . active --names rust blood blood-next --cases source diff markdown type large --rounds 6 --events 200 --pictures --resources-only --stop-on-error
python3 -B tools/run.py . pace --names rust blood blood-next --cases source diff markdown --rounds 6 --events 200 --pictures --window-samples --stop-on-error
```

Use the reader and audit commands below. Each block contains the three
builds, and each set of six blocks uses all six orders. A window sample
can arrive only after registration, which itself follows visibility. The
first such sample is an upper bound on the time until a visible update.
A key-window notification measures focus. It does not establish that the
first character was drawn.

The launch clock starts in the parent immediately before invoking the
executable. This includes process startup and bypasses Launch Services.
The first pass uses a fresh synthetic home for each process, with ordinary
system caches. The repeat starts a new process in that same home 250 ms
after clean exit. It must restore the same project and saved window ID.
The driver checks the first acquired Metal layer against the measured
window's view hierarchy. It requires the focus, visibility, observer and any
first edit to refer to that window. The request time precedes acquisition.

To check how much returning an extra marker to Rust matters, repeat the
scroll trials with a different tag and add `--rust-wheel consume`. The
same responder receives each wheel. Dequeue then returns no event for
the marker. `--rust-wheel native` instead asks the host to route the
synthetic event itself. Any change in distance or missed event invalidates
the trial. Keep separate summaries for each delivery path.

### Additional code scrolling trials

Keep these optional cases separate from the original source score. The
module has short and long lines, blank lines, Unicode comments and nested
Rust functions. Dense uses a token-heavy array. Longscroll uses the same
100,000-line file as the typing trial. Glide uses the module with a repeating
speed change and reversal. Each 20-event burst covers 480 points net.
Any remaining steps cover 24 points each. This exercises the delivery of
changing deltas. It does not simulate physical trackpad momentum or timing.

```sh
python3 -B tools/run.py . extended --names rust blood blood-next --cases module dense glide longscroll --rounds 6 --events 200 --pictures --resources-only --stop-on-error
```

All four use the same event count, time interval, viewport and net
distance as source. The offline audit regenerates every extended fixture
and compares its bytes, the requested action script, captured frame digest,
wheel count and final saved displacement with the recorded evidence.

### Verifying a private candidate

`summarize.py` supports earlier controls and generic compiler comparisons.
For an RC1 claim use the following additional audit from the build checkout.
Keep the exact staged executables, observer, tools, complete series folders
and keystroke folders. Use the full candidate SHA recorded at build time.
This checks the private entry, all three commits and Git trees, the driver
from that revision, staged executables, observer, saved profiles, launch
ownership, delivery paths and underlying logs. A regular Blood build cannot
stand in for the private one.

```sh
python3 -B "$scripts/rc1_evidence.py" --rc1-revision "$candidate" --stage "$lab/stage" \
    "$lab/stage/series/start" "$lab/stage/series/active" "$lab/stage/series/pace"
```

Append any restored first-key folders to the command as well. If the
measurements were taken on a different Mac, use their collected paths
with the same frozen build stage.

## First rendered edit in a restored draft

If you skipped the first-key build above, build its observer on the build Mac after
`observer.py` and before copying the folder to the test desktop.

```sh
python3 "$scripts/first_key.py" "$lab/stage" --build
```

On the dedicated desktop at 1920 × 1080 and 1×, use a fresh tag for
each series. Keep the synthetic projects and result directories together.

```sh
python3 -B tools/first_key.py . --live draft --rounds 6
python3 -B tools/first_key.py . --live many --rounds 6 --extra 15
python3 -B tools/first_key.py . --live large --rounds 6 --lines 100000
```

The first two series restore a changed 1,800-line file with one or 16 tabs.
The large case restores one edited 100,000-line file, including the original
bytes and unsaved draft. Keep these cases separate. All place the caret in
the first comment. The test posts one `a` inside the process as the window takes focus.
During the opening animation the window can report a smaller size. The
first-key observer requests a constant 1180 × 760 image for this 1× fixture.
It verifies the buffer dimensions and the final window size before accepting
the trial. It records a 340 × 60 strip and uses the next line to align captures. This observer stops accepting strips 1.75 s after focus,
before the separate final screenshot. Publish each pair of timestamps only
after the complete strip has been flushed. Both the live test and the replay
reject orphaned timings. A no-input control must never match the edited line.
A separate edit delayed by 800 ms identifies the changed pixels. The mask
requires a brightness difference of at least 48 across at least 150 stable
pixels in 80 columns. The first matching sample must follow the input,
and the final sample must still match. The normalized absolute error
threshold is 0.18. Each trial also checks the draft, caret, tabs, original
bytes in the draft and the untouched file on disk.

To replay the evidence locally, point `data` at the retrieved `keystroke`
directory. The frozen staging directory supplies the exact tools and binaries.

```sh
python3 -B "$scripts/audit_key.py" --stage "$lab/stage" "$data/draft" "$data/many" "$data/large"
```

Use the elapsed time from process launch as an upper bound. When the
first sample already contains the edit, the capture cannot distinguish
an earlier frame from a later one during observer registration. The
time from posting the key to seeing the sample includes registration
and scheduling. It does not measure physical keyboard or display latency.

## Migration and rollback on a spare desktop

Use a fresh comparison stage with its own Rust control as above. Make a
private RC1 app by running `nix develop --command just rc1` from the exact
candidate checkout. Compile a separate driver beside a signed copy of that
bundle. Keep the driver, executable and temporary projects together.

```sh
python3 -B "$scripts/recovery.py" "$lab/stage" --build "$PWD/target/rc1/Beak Blood RC1.app"
```

Only on the dedicated, unlocked test Mac, change into that staged copy
and run the following. Choose a new name for each live trial.

```sh
python3 -B tools/recovery.py . --live first
python3 -B tools/recovery.py . --audit first
```

The driver runs in the test copy of the app and removes its loader setting
before starting children. All four launches have private homes and use the
same disposable project. Window captures cover only the test app. The first
Rust run edits a seeded draft. The script adds a synthetic, uncompleted
`transfer-v1` receipt to that profile and copies it with `rc1_profile.py`.
RC1 must restore the transfer, type another character and publish the new
draft. Only then does the test kill that RC1 child. Restart must recover its
new draft. A final Rust launch must independently recover its own version.
The fixture file must remain byte-identical throughout. This exercises
recovery after a completed checkpoint. A crash before it or a loss of power
can still lose recent changes.

Keep the whole `recovery/first` directory to recheck the two final
profiles, the app and Rust digests, the logs, the four images and the
project bytes with `--audit` on a copy of the stage. Rechecking does not open
a window. Review the four images as well. A valid PNG alone says nothing
about the text it shows.

## Historical comparison

The earlier three builds are stock Rust 0.1.11 at `e6afd7f`, the Rust comparison
branch with its Rune patches, and the Blood comparison branch. Each uses its
normal release profile with the same small test driver linked into the
executable. The compiler, app revision, executable digest and driver digest
are recorded beside each binary. The private review bundles created by
`just review` do not contain this driver.

## Build from committed revisions

The build Mac needs Xcode, Nix, Python 3.9 or later, the two checkouts,
and the dependencies of their locked development shells and Cargo builds
in their local caches. Commands below start at the Blood checkout. Set
`rust` to the path of the Rust lab checkout. Replace the two revisions if
you want to measure different candidates.

```sh
lab=$(mktemp -d)
scripts="$PWD/scripts/comparison"
python3 "$scripts/build.py" "$lab" rust "$rust" --rust-011
python3 "$scripts/build.py" "$lab" rust-tuned "$rust" --revision 04f12e5
python3 "$scripts/build.py" "$lab" blood "$PWD" --revision 278f308
python3 "$scripts/build.py" "$lab" blood-original "$PWD"
python3 "$scripts/portable.py" "$lab" "$lab/stage" --original
python3 "$scripts/observer.py" "$lab/stage"
python3 "$scripts/showcase.py" "$lab/stage" --build
python3 "$scripts/stress.py" "$lab/stage" --build
```

The build script archives the selected Git commits under `sources/`.
Uncommitted changes are excluded. The staging step copies only binaries,
metadata and the runner. It replaces a Nix libiconv path in the two Rust
copies with Apple's libiconv and signs the copies ad hoc, as for the review
bundle. It records both digests. The original build files stay intact.
The optional historical pair also requires the 0.0.23 development shell.
For the three current builds only, omit the blood-original command and
the `--original` flag. The last three commands compile the optional
single-window observer, movie recorder and endurance helpers. Run them
from the **source** tree against the staging directory, once each.
The staged directory can be copied to a fresh temporary folder on a second
Apple silicon Mac with Apple Git and Python. No installation is required.

## Run on a dedicated test desktop

Change to the staged directory on the test Mac. Use a new series name each
time. The warm-up checks placement and collects example window captures.
Keep the pointer away from the test window. Avoid concurrent tests, builds,
power mode changes, display changes and other heavy workloads.

```sh
python3 tools/run.py . warm --rounds 1 --events 33 --cases start type large source diff markdown --pictures --stop-on-error
python3 tools/run.py . launch --rounds 18 --cases start --stop-on-error
python3 tools/run.py . active --rounds 12 --events 200 --cases type large source diff markdown --pictures --stop-on-error
python3 tools/run.py . quiet --rounds 6 --cases idle empty hidden --stop-on-error
```

Each series gets freshly created Git repositories inside its own directory.
The runner checks the project root and Git metadata before launches, sets a
Git lookup ceiling and disables global Git configuration. Each process has
its own home, settings, state, update fixture and readiness directory.
The driver posts synthetic events to its own app queue. It requests a
ScreenCaptureKit image only of the matching window ID and process ID.
There is no desktop capture. Still images are taken after measurement.

For each case, every block runs all three apps once. A cycle of six blocks
uses all six orders, so each app goes first, second and third twice. Cases
are shuffled within a block using the recorded seed. Each app starts in a
new process. System caches are allowed to stay warm.

| Case | What the driver does |
|---|---|
| start | Open the small source project. Record the first drawable request, unocclusion, key-window notification, app readiness and first nonzero Metal presentation time separately. |
| type, large | Open 1,800 or 100,000 lines of Rust. Insert 200 letters with a nominal 40 ms interval. Check every byte of the draft, its disk baseline and the caret. |
| source, diff, markdown | Scroll 200 times by 24 points, nominally every 8.33 ms. The diff has 25 changed files. The Markdown page has 120 sections. Check the tab, every wheel and the final displacement of 4,800 points. |
| idle, empty, hidden | Leave an open file, no tab, or a window ordered out. Allow seven seconds to settle, record a six-second transition, then measure about ten seconds at rest. Use the actual elapsed time recorded in each trial. |

The non-launch window is 1180 by 760 points, at either 1× or 2× backing
scale. The startup trial uses the app's initial window size. A wheel is
posted as a marker and delivered at dequeue. Blood reads the wheel from the
queue. The Rust host needs delivery to the hit-tested view's wheel responder.
Synthetic input bypasses hardware and the system-wide event path. This
matters when interpreting differences of a few milliseconds.

## When Metal reports zero for every presentation

Keep the default mode for physical displays with valid presentation times.
On the 60 Hz remote desktop used in this review, even the presented handlers
for visible windows returned zero. Discard these as timing data. A zero here
does not say whether a frame appeared or was dropped.

Run the counter trials **without** a capture stream. Run the separate timing
trials with the observer. Both modes require a working graphical session.
Use new series names and stop on failure.

```sh
python3 tools/run.py . active2 --rounds 12 --events 200 --cases type large source diff markdown --pictures --resources-only --stop-on-error
python3 tools/run.py . quiet2 --rounds 6 --cases idle empty hidden --pictures --resources-only --stop-on-error
python3 tools/run.py . starts2 --rounds 18 --cases start --window-samples --stop-on-error
python3 tools/run.py . updates2 --rounds 12 --events 200 --cases type large source diff markdown --window-samples --pictures --stop-on-error
python3 tools/run.py . previous2 --rounds 6 --events 200 --names blood-original blood --cases type large source --pictures --resources-only --stop-on-error
```

The timing observer follows the test process and the ID of one window.
It uses only complete samples and [WindowServer display times](https://developer.apple.com/documentation/screencapturekit/scstreamframeinfo/displaytime).
The registration and first-window counters include the cost of attaching the
observer during the launch animation. For input, pair the first subsequent
drawable request with the first sampled update at or after that request.
The sample can be unrelated to the change and one sample can cover several
inputs. The observer may skip frames. The results describe window updates.
They cannot establish when a pixel reached physical glass or arrived at a
remote viewer. Keep GPU command times, input times and window gaps separate.

The historical Blood run is a paired counter test. The older rewrite lacks
the Files header, so the first click moves up one row. The diff workflow
changed and that build does not save a comparable Markdown page offset.
Neither case qualifies for this comparison.

## Longer checks and recordings

On the same dedicated desktop, run the following separately from the timed
series. None of these steps are needed to read the retained measurements.

```sh
python3 tools/showcase.py . --live demo3
# In the candidate staging directory, built with --candidates and the
# additional helper step from the source checkout described above.
python3 -B tools/stress.py . --live tabs3 --kind tabs --names rust blood blood-next
python3 -B tools/stress.py . --live output3 --kind output --units 90 --names blood-next
python3 -B tools/stress.py . --live editor3 --kind editor --units 90 --names blood-next
python3 -B tools/stress.py . --live mixed3 --kind terminal --units 2880 --names blood-next
python3 -B tools/stress.py . --audit mixed3 --names blood-next
```

The recorder captures only the current test window and writes silent H.264
clips. The tab case checks 25 named files, revisits a warm pair and then
five older tabs. The mixed case substitutes an inert writer for the shell.
Each ten-second cycle adds 1,200 coloured rows, types one letter in the
editor and sends 65 wheel steps each way. Use 3 units for a rehearsal and
2,880 for eight hours. The output and editor cases isolate each workload.

A changing cursor position request needs an exact reply each cycle. The
writer also paints four coloured bands at the end. The checker reads the
bands from the final capture of the test window. These checks cover
processing throughout the run and delivery through its last row. They do
not check every intervening pixel or model a particular agent. Preserve
the full stage and endurance directory to recheck the receipts with
`--audit` on a trusted build. Each receipt records the draft and baseline
checks where applicable, the event totals, sampled heap and descriptor
counts and process footprint. A single pass cannot rule out every leak.

## Sample projects for manual checks

Run `python3 "$scripts/samples.py" /path/to/new-samples` using an unused
directory with a version of Apple Git that supports relative worktree paths.
Give each app its own `Compass` project. Both have a second worktree named
`Harbor`, one staged file, two unstaged files and one untracked file.
Move each pair together so their worktree links remain valid.

## Read the results

Copy the requested series directories back to the build machine or copy
`summarize.py` to the test machine. Only `plan.json` and `results.jsonl`
are needed per series. Run the following in the staged directory with
`scripts` pointing to the comparison scripts.

```sh
python3 "$scripts/summarize.py" series/launch series/active series/quiet
python3 "$scripts/summarize.py" --json series/launch series/active series/quiet > comparison.json
(cd "$scripts" && python3 -B -m unittest -v test_comparison test_first_key test_stress)
```

For the separate virtual-display runs use the matching plan and scripts.
The audit reads the raw counters, actions, draft digests and capture hashes
without launching Beak. For the RC1 comparison it reopens the saved windows for
all three builds and verifies the active tab and the final draft or scroll position.
It uses macOS Mach timebase conversion.

```sh
python3 "$scripts/audit.py" --source tools series/active2 series/quiet2 series/starts2 series/updates2 series/previous2
python3 "$scripts/summarize.py" --json series/active2 series/quiet2 > counters.json
python3 "$scripts/summarize.py" --json series/starts2 series/updates2 > windows.json
python3 "$scripts/summarize.py" --json series/previous2 > historical.json
```

The summary rejects missing, duplicate, invalid and unbalanced trials.
Keep failed series for diagnosis. Exclude warm-ups and rerun incomplete
cycles with new names. The report uses trial medians, with min, quartiles
and max in JSON. A percentage change uses the median of the ratios of
matched trials within blocks. The JSON also counts how often a candidate
used less than its reference. These are descriptive results for this setup.

- CPU is process user plus system time between markers, with Mach ticks
  converted using the host timebase and cross-checked against `getrusage`.
  Instructions and cycles help separate changes in work from core scheduling.
  Child process CPU is listed separately.
- Energy is the process counter `ri_energy_nj` in millijoules when available.
  Treat it as a CPU energy estimate. It excludes total display, GPU and
  machine power. Zero or missing deltas are omitted from comparisons.
  GPU time sums completed command-buffer durations and can overlap.
- The early idle interval includes any remaining caret blink. The main idle interval starts after the ten-second blink policy expires. Both intervals have their own CPU, duration and frame counters.
- Memory is the physical footprint in MiB at the end of the interval and
  the lifetime peak up to that point. The peak includes launch and setup.
- A frame counts when Metal reports a nonzero `presentedTime`. The timing
  proxy pairs each injected event with the first presentation whose drawable
  request followed it. Several events can share a frame. It includes queuing
  and cannot identify the exact frame carrying a particular edit. At least
  95% of inputs must have a following presentation. The actual draft and
  scroll checks guard against lost work.
- Pacing measures intervals between presentations, including any deliberate
  gaps between inputs. Typing has a longer nominal gap than scrolling. Tail
  values use nearest ranks within each trial, then the median across trials.
  Counts above 25, 50 and 100 ms are also available. Compare like cases at
  the same refresh rate. A 60 Hz display cannot establish 120 Hz performance.

## Compare Blood releases

Use this branch’s scripts for both builds. The pair compares the earlier reviewed
app with this branch. It includes the compiler, locked dependencies and the
vendored UI and VT changes. Keep this pair out of the three-way and historical
results. Supply a Git checkout containing both revisions and both pinned development
shells. The timing driver is unchanged.

```sh
lab=$(mktemp -d)
scripts="$PWD/scripts/comparison"
python3 "$scripts/build.py" "$lab" blood "$PWD" --revision 278f308
python3 "$scripts/build.py" "$lab" blood-next "$PWD" --revision HEAD
python3 "$scripts/portable.py" "$lab" "$lab/stage" --upgrade
```

On an **unlocked, dedicated Mac only**, change to the staged directory and use
the same precautions as for the main runs. The following trial takes focus and
uses a single still image of the test window after each measurement.

```sh
python3 tools/run.py . upgrade --rounds 6 --events 200 --names blood blood-next --cases type large source diff markdown --pictures --resources-only --stop-on-error
```

To analyse the series offline, set `scripts` to this branch’s comparison tools
and run the readers in the staged directory.

```sh
python3 -B "$scripts/audit.py" --source tools series/upgrade
python3 -B "$scripts/summarize.py" series/upgrade
```

The reader requires two distinct Blood releases and executables, the same driver
and an equal number of trials in both orders. The change is relative to the build
named `blood`. Both versions use the current Files header and scroll checks.

## AppKit allocation checks

Run the following from the Blood root using the Blood version pinned by each
revision. Each build uses an archived tree and a separate compiler database.

```sh
nix develop --command python3 -B scripts/comparison/pools.py /tmp/before --build 11817ff
nix develop --command python3 -B scripts/comparison/pools.py /tmp/after --build 39de1a3
```

Copy each directory to the spare Mac. In each, run
`python3 -B pools.py . --measure first`. No activation, input or capture is
needed. The probe creates an invisible AppKit window with a real UiMetalView.
It calls each of nine Blood methods 1,000 times to warm up and then records
20 groups of 1,000. It reports median changes in live process allocations
and bytes from `malloc_zone_statistics`. The output under `first/trial.txt`
retains every group, including any one-time cache growth. Confirm the result
separately in a sustained app session with the actual editor and terminal.

## Unattended editor and terminal test

This is a durability check for the Blood app on Apple silicon. The regular
`--headless-render` path paints to a Metal texture, with a final PNG of just
that texture. It works without keyboard focus. It cannot measure display
cadence, prove that the window stays visible or exercise AppKit keyboard
delivery. Use the separate desktop trials for those questions.

Build from the Blood root using the pinned toolchain for the revision. The
destination must be new. Use `--rc1` for `beak.rc1.main`. The test then restores
sessions and notes from RC1’s private directory in the temporary home and
checks that the regular state directory stays empty. For the standard entry
point or an older revision, omit that flag. Only the archived test copy links
the event generator. Do not distribute that executable.

```sh
nix develop --command python3 -B scripts/comparison/offscreen.py /tmp/beak-soak --build HEAD --rc1
```

Copy the resulting directory to the test Mac. Run in that directory with the
machine awake and no concurrent benchmarks. Use a fresh name each time.

```sh
python3 -B offscreen.py . --live pilot --kind terminal --units 3
python3 -B offscreen.py . --audit pilot
python3 -B offscreen.py . --live mixed --kind terminal --units 2880
python3 -B offscreen.py . --audit mixed
```

The `terminal` workload combines an editor and a real private PTY. Optional
`editor` and `output` controls isolate each. Every ten seconds the driver
posts one character and 65 wheel steps in each direction through Blood’s
event queue. The PTY writes 1,200 numbered rows per cycle and verifies a
cursor-position reply from Beak. The eight-hour run expects 2,880 edits,
374,400 posted wheel events and 3,456,000 rows. Wheel posts count accepted
inputs. The test also checks each turn and return, independently of the
event counter. At each stop it reads the published window state and checks
the disk baseline, the full draft hash, the caret and vertical position
(1,560 points down, then zero). A hook in the temporary source tree reads
the first six line numbers from the completed 2× offscreen Metal texture.
The two stops must show two digits and one digit respectively. All 80 × 240
pixel masks at the same stop must agree. Each cycle needs new completed
frames in both directions. The audit checks the final draft, caret, disk
bytes, terminal progress, final colour bar and elapsed time. This exercises
the private renderer without measuring presentation on a display.

Trials of 90 cycles or longer also check sustained growth. Discard the
first quarter, capped at 30 minutes. Use the first subsequent block of
one eighth of the run (capped at 10 minutes) as a baseline. Compare its
medians with every subsequent complete block and the last block ending
at exit. The limits above baseline are one open descriptor, 12,000 live
allocations, 6 MiB of live heap and 16 MiB of physical footprint. These
are screening thresholds for this fixture. They allow for glyph caches,
terminal history, the growing draft and allocator variation. Inspect
smaller trends and individual peaks separately. The visible-window stress
runs use different sampling and remain descriptive controls.

Keep the entire staged directory, including `input.json` and `endurance/`.
Re-audit only your own trusted builds. The audit checks the build and
fixture hashes, reads the saved session and uses the staged image verifier.
A missing receipt, a skipped cycle or a mismatched reply fails the test.

## A foreground job in a private terminal

The same offscreen build supports a separate interactive exercise. Use the
dedicated test Mac with its existing Python 3 interpreter and a fresh name.
The peer is a small local program. It accepts no commands and contacts no
external service. It runs only in the PTY inside the test app.

```sh
python3 -B agent.py . --live review --turns 3600
python3 -B agent.py . --audit review
```

The exercise starts at a shell prompt advertising bracketed paste. Beak
must decline to send a review there. The peer then hands the PTY to a new
foreground process group. This job enters the alternate screen, switches
cursor mode, reads typed Unicode, receives a resize, redraws a changing
diff, and checks a cursor reply every 12 updates. It must receive one
complete fenced review in a bracketed paste with no trailing Return.

The driver requests Quit while the job is in front, types a character
that the dialog must consume, cancels and uses the Terminal command to
restore keyboard focus. The same job must receive the next character
and Control-C. Finally the original shell regains the PTY and writes
10,000 rows. The final image must contain the terminal’s colour marker,
with the source unchanged and no accidental editor draft. Keep
`interactive/` with the build for rechecking. The count measures
updates sent by the peer. Neither it nor a cursor reply establishes the
number of frames visible on a display.
