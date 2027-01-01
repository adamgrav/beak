# Measurements

> Historical notes from the rewrite. For the current app, see the [Beak manual](manual.md).

Beak in Blood next to Beak 0.1.2 in Rust, which this is a rewrite of. Release builds on an M3 Pro,
25 December 2026, with a window of 1440×900 on a display with one pixel a point and 60 frames a second.
Medians, with the two taking turns. Lower is better everywhere, and the better one is bold.

In short: typing, long files, the diff and the size of the app got better. Scrolling a file or a page, startup
and memory at rest got worse.

## The app

| | Rust | Blood |
| --- | ---: | ---: |
| First frame, 4 files | **137 ms** | 199 ms |
| First frame, 200 files, 106,000 lines | **135 ms** | 202 ms |
| Memory five seconds later, 4 files | **36 MB** | 51 MB |
| Memory five seconds later, 200 files | **73 MB** | 130 MB |
| The program | 33.1 MB | **11.7 MB** |
| Disk image | 14.0 MB | **5.6 MB** |

Fifteen launches each.

## At work

What each app spends on the same input at the same times: 360 steps of the wheel in three seconds, or 105
characters, one every 40 ms. Both windows are in view. Cycles are the ones to compare. A share of a core also
depends on how fast macOS runs it, and it runs slower when there is less to do.

| | Rust | | | | Blood | | | |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| | Cycles | Power | Core | Memory | Cycles | Power | Core | Memory |
| Typing in a file | 1,765 M | 36 mW | 26% | 157 MB | **622 M** | 11 mW | 12% | 153 MB |
| Typing in a Markdown page | 2,321 M | 60 mW | 27% | 155 MB | **699 M** | 12 mW | 12% | 152 MB |
| Typing in a file of 100,000 lines | 6,963 M | 1,448 mW | 47% | 617 MB | **1,964 M** | 324 mW | 20% | 291 MB |
| Scrolling a file | **851 M** | 17 mW | 21% | 160 MB | 1,009 M | 22 mW | 28% | 217 MB |
| Scrolling a Markdown page | **595 M** | 15 mW | 15% | 156 MB | 1,039 M | 24 mW | 27% | 153 MB |
| Scrolling a file of 100,000 lines | **892 M** | 33 mW | 16% | 223 MB | 1,175 M | 46 mW | 16% | 249 MB |
| Scrolling the diff of 200 files | 4,167 M | 1,207 mW | 39% | 216 MB | **2,233 M** | 99 mW | 39% | 293 MB |
| Nothing, for three seconds | **3 M** | 0 mW | 0.1% | 37 MB | 5 M | 0 mW | 0.2% | 52 MB |

- Medians of three rounds. Power is what macOS counts for the app's processor time, without the screen and
  graphics. It varies by a third from round to round.
- In the diff and the long file Rust needs the fast cores, which is where the power goes.
- With one window at rest and its caret blinking Blood takes about 0.6% of a core, with two 1% and with four 1.5%.

Blood's `ui` draws the whole window anew for each frame, where Rune keeps what only moves. [A changed copy of
it](../vendor) does so for less. In millions of cycles, with the app otherwise the same:

| | As released | Changed |
| --- | ---: | ---: |
| Scrolling a file | 1,586 | **1,009** |
| Scrolling a Markdown page | 1,551 | **1,039** |
| Scrolling a file of 100,000 lines | 1,801 | **1,175** |
| Scrolling the diff of 200 files | 2,895 | **2,233** |

The share of a core did not go down with it (25% and 28% for a file), nor did the power (17 and 22 mW): macOS
runs the core slower instead.

An earlier version of this page had 2,287 M instructions for scrolling a file and 60 M for doing nothing in
Blood. Those were too many: the clock of the measurement itself had the app draw once more for each step, and
its window was out of view.

## Frames that come late

What is above is only the processor's work. It didn't show that the diff stuttered in Blood where files with
long gaps on one side came by. The lines that fill such a gap were triangles as high as the gap, and `ui` has the
graphics chip look at every pixel in the box around a triangle. Now each line of code has its own short ones.

Scrolling fast down and up a diff of 25 files for two seconds, three runs each, as Metal's own log has it:

| | Rust | Blood before | Blood |
| --- | ---: | ---: | ---: |
| Frames later than 18 ms | 5–7 | 9–20 | **1** |
| Graphics, the slowest frame | **7 ms** | 84–107 ms | 7–9 ms |
| Graphics, the slowest tenth | **4–5 ms** | 25–50 ms | 5 ms |

The short triangles cost the processor more: 2,626 M instructions for the scroll through that diff, where it takes
1,812 M without any such lines and Rust 11,116 M. The other numbers for the diff on this page are from before this.

## With Blood 0.0.23

The numbers above and below are from Blood 0.0.22. With 0.0.23, which Beak uses now, it is about as fast. These
are millions of instructions, as other work on the computer that day made cycles and times uneven:

| | 0.0.22 | 0.0.23 |
| --- | ---: | ---: |
| Typing in a file | **725** | 750 |
| Typing in a Markdown page | **778** | 802 |
| Typing in a file of 100,000 lines | **6,760** | 6,765 |
| Scrolling a file | **1,124** | 1,189 |
| Scrolling a Markdown page | **1,096** | 1,172 |
| Scrolling a file of 100,000 lines | **1,024** | 1,069 |
| Scrolling the diff of 200 files | **3,669** | 3,836 |

- Medians of three or four rounds, taking turns.
- The first frame came as soon with both: after 336 and 325 ms with 4 files and 305 and 300 ms with 200, medians of
  16 launches each. Rust took 212 and 213 ms on the same busy computer.
- Memory did not change by more than 5%. The program went from 11.5 to 11.4 MB.
- The benchmarks of `packages/editor` and `packages/markdown` were within 3%.
- The changes to `ui` still help. As released it takes 1,932 M instructions to scroll a file.

## Its parts

Measured on their own while they were written, 24 and 25 December 2026, in milliseconds unless it says
otherwise.

| | Rust | Blood |
| --- | ---: | ---: |
| Changes of this repository | **93** | 95 |
| Changes of Blood's repository | 333 | **308** |
| Searching Blood's repository for `fn ` | **298** | 315 |
| The same with a regular expression | 1,479 | **270** |
| Comparing 1,270 files | 63–70 | **50–53** |
| Colouring code, per second | 48 MB | **56 MB** |
| Reading 1 MB of Markdown | 4.6–4.9 | **4.1–4.6** |
| `cat` of 100 MB in the terminal | 730 | **470** |
| Drawing an SVG picture, Firefox's logo | 10.2 | **3.6** |
| Drawing an SVG picture, a key of a keyboard | **1.6** | 2.2 |
| Laying out the largest flowchart | 7.6 | **5.9** |
| Laying out a sequence diagram | **0.23** | 0.73 |

The columns for Rust are what Beak in Rust uses for the same.

`just bench ~/some/repo` measures startup and memory again.
