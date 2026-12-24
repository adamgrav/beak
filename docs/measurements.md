# Measurements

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
