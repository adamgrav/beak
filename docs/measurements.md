# Measurements

Release builds of 0.1.2, 24 December 2026, on an M3 Pro with a window of 1440×900.
Memory is what it settles at, with SF Mono; JetBrains Mono with its icons adds about 12 MB.

| | 0.1.1 | 0.1.2 |
| --- | ---: | ---: |
| Memory, 4 files | 106 MB | 67 MB |
| Memory, 200 files, 106,000 lines | 195 MB | 125 MB |
| First frame, either | 150 ms | 150 ms |
| The program | 46.5 MB | 32.9 MB |
| Disk image | 24.2 MB | 14.0 MB |

- The column for 0.1.1 is from a Mac with JetBrains Mono, of which it loaded all 16 styles: 39 MB.
- About 100 MB more is in use while anything is drawn, and for a second after: macOS sets it aside for
  every app that draws with Metal. A blinking caret kept it there. It now stops after ten seconds.
- Of the 67 MB, 40 are the two pictures of the window that Metal swaps. An empty window takes 18.
- `Beak.app/Contents/MacOS/beak FOLDER` shows the opening screen, as macOS gives an app its folders in
  another way. Measure the app with `open -a Beak FOLDER`, or run `target/release/beak FOLDER`.

## Typing and scrolling in 0.1.3

What Beak spends on the same input, 25 December 2026: 105 letters, one every 40 ms, or 360 steps of the wheel in
three seconds. Medians of three runs, one change after the other.

| | Instructions | | Cycles | |
| --- | ---: | ---: | ---: | ---: |
| | Before | After | Before | After |
| Typing in a file of 100,000 lines | 31.1 bn | 20.9 bn | 7.2 bn | 5.9 bn |
| Typing in a file of 1,800 lines | 2.5 bn | 2.4 bn | 2.0 bn | 2.1 bn |
| Scrolling the split diff of 25 files | 11.6 bn | 9.0 bn | 3.9 bn | 3.2 bn |

Typing once more, with how far a file is scrolled kept by Beak and not by Rune's `layout_handle`:

| 105 letters | Instructions | | Cycles | |
| --- | ---: | ---: | ---: | ---: |
| | Before | After | Before | After |
| In a file of 100,000 lines | 20.6 bn | 13.8 bn | 5.7 bn | 4.1 bn |
| On one long line, in a file of 1,800 lines | 2.4 bn | 2.1 bn | 1.5 bn | 1.3 bn |
| On short lines, in the same file | 1.9 bn | 1.7 bn | 1.2 bn | 1.1 bn |

- The handle went through all lines for each letter. It also had a second frame drawn for each letter that made the
  longest line longer, with nothing new in it: 157 frames for 104 letters, and 101 now.
- For the marks beside changed lines, each letter has the file compared with what it was. That is now done 64 bytes
  at a time and not letter by letter.
- With two sides, each line of a diff had seven to ten elements for the gaps and stripes, and the stripes were drawn
  one by one. It has four or five now, and a picture that repeats for the stripes.
- Without any of those elements the diff would take 7.2 bn instructions. The rest of it, and of typing in a long
  file, is mostly Rune's.

## Built for speed

Beak was built for size (`opt-level = "s"`) up to 0.1.3, and is built for speed (`opt-level = 3`) since. The same
input as above with Rust 1.101, 25 December 2026, but in a diff of 200 files. Medians of three runs.

| | Instructions | | Cycles | |
| --- | ---: | ---: | ---: | ---: |
| | Size | Speed | Size | Speed |
| Typing in a file of 1,800 lines | 2.0 bn | 1.7 bn | 1.7 bn | 1.6 bn |
| Scrolling the split diff of 200 files | 9.8 bn | 8.6 bn | 2.5 bn | 2.2 bn |

- Typing in a file of 100,000 lines takes about 13 or 19 bn instructions when built for size, and 10 or 14 bn when
  built for speed. Which of the two a run takes changes from one to the next; why is not known.
- The program is 39.4 MB instead of 33.0, and the disk image 16.4 MB.
- The first frame comes as soon as before. With 200 files 0.1.4 takes 82 MB and 0.1.3 79, in eight launches of each.
  0.1.4 is also the first with Rust 1.101, so which of the two it comes from is not known.
- Those were on a screen that isn't Retina, where the two pictures of the window take about 30 MB less than in the
  table at the top. Compare memory on the same kind of screen.
- Building only the 15 busiest crates of Rune for speed gave half of it for half the size. `#[optimize(speed)]` on
  Beak's own functions gave nothing, as nearly all of the work is in Rune.

## Earlier

Release builds, 23 December 2026. Medians of three or four launches.

| | 4 files | 200 files, 106,000 lines |
| --- | ---: | ---: |
| First diff on screen | 135 ms | 1,622 ms |
| Memory | 110 MB | 207 MB |

- VS Code 1.150 with an empty profile and no extensions used 995 MB on the 4-file repository (one run).
- Scrolling the large repository 36,000 px took 4.7 ms of CPU per frame at p95, measured offscreen.
- The table is from when Beak opened on the diff. It now opens on the files, in about 130 ms for both
  repositories, and reads the changes in the background. A change on disk takes one frame of about 65 ms on the
  large one.
- Showing the large diff for the first time took one frame of about 560 ms then. On 25 December, with a repository
  made the same way, the slowest frame took 56 to 58 ms, and with 25 files 28 to 31 ms. 0.1.1 was as quick. What
  made the difference is not known.

`just bench ~/some/repo` measures startup and memory again.
