# Measurements

Beak in Blood next to Beak 0.1.2 in Rust, which this is a rewrite of. Release builds on an M3 Pro,
25 December 2026, with a window of 1440×900 on a display with one pixel a point and 60 frames a second.
Medians, with the two taking turns. Lower is better everywhere, and the better one is bold.

In short: typing, long files and the size of the app got better. Scrolling, startup and memory at rest got
worse.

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

Processor time as a share of one core, instructions, and memory while it goes on. Both apps get the same
input at the same times: 360 steps of the wheel in three seconds, or 105 characters, one every 40 ms.

| | Rust | | | Blood | | |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Typing in a file | 27.4% | 2,526 M | 158 MB | **18.3%** | 1,332 M | 158 MB |
| Typing in a Markdown page | 25.7% | 3,794 M | 155 MB | **18.8%** | 1,300 M | 157 MB |
| Typing in a file of 100,000 lines | 44.5% | 29,087 M | 618 MB | **26.6%** | 7,361 M | 296 MB |
| Scrolling a file | **24.2%** | 851 M | 160 MB | 39.2% | 2,287 M | 218 MB |
| Scrolling a Markdown page | **19.8%** | 574 M | 156 MB | 39.3% | 2,218 M | 158 MB |
| Scrolling a file of 100,000 lines | **22.9%** | 705 M | 226 MB | 38.0% | 1,870 M | 254 MB |
| Scrolling the diff of 200 files | **37.7%** | 10,916 M | 212 MB | 40.8% | 5,461 M | 296 MB |
| Nothing, for three seconds | **0.2%** | 2 M | 37 MB | 0.9% | 60 M | 153 MB |

- Five rounds each, and three for the file of 100,000 lines.
- Scrolling costs more because Blood's `ui` draws the whole window anew for each frame, where Rune keeps what
  only moves. About a sixth of that goes into `ui` converting the colour of every piece of text.
- With one window at rest it takes about 1% of a core, with two 1.5% and with four 2.2%.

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
