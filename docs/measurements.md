# Measurements

Release builds of what comes after 0.1.1, 24 December 2026, on an M3 Pro with a window of 1440×900.
Memory is what it settles at, with SF Mono; JetBrains Mono with its icons adds about 12 MB.

| | 0.1.1 | Now |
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

## Earlier

Release builds, 23 December 2026. Medians of three or four launches.

| | 4 files | 200 files, 106,000 lines |
| --- | ---: | ---: |
| First diff on screen | 135 ms | 1,622 ms |
| Memory | 110 MB | 207 MB |

- VS Code 1.150 with an empty profile and no extensions used 995 MB on the 4-file repository (one run).
- Scrolling the large repository 36,000 px took 4.7 ms of CPU per frame at p95, measured offscreen.
- The table is from when Beak opened on the diff. It now opens on the files, in about 130 ms for both
  repositories, and reads the changes in the background. On the large one, showing the diff for the
  first time takes one frame of about 560 ms, and a change on disk one of about 65 ms.
- That slow first diff is mostly `DiffState` measuring the length of every
  line before it is drawn. Loading full texts only when needed might avoid it; untested.

`just bench ~/some/repo` measures startup and memory again.
