<p align="center">
  <a href="https://countermatter.com/beak/">
    <picture>
      <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="media/mini-dark.webp">
      <source media="(max-width: 600px)" srcset="media/mini-light.webp">
      <source media="(prefers-color-scheme: dark)" srcset="media/dark.webp">
      <img src="media/light.webp" width="900" alt="Beak. A fast, lightweight code editor. A project, its README and a terminal in one window.">
    </picture>
  </a>
</p>

<p align="center">
  <strong><a href="https://github.com/adamgrav/beak/releases/latest">Download for Mac</a></strong> &nbsp;·&nbsp;
  <a href="https://countermatter.com/beak/">Live demo</a> &nbsp;·&nbsp;
  <a href="https://github.com/adamgrav/beak/blob/main/docs/manual.md">Manual</a>
</p>

## Performance

**100,000 lines of plain text.** Lower is better.

<p align="center">
  <picture>
    <source media="(max-width: 695px) and (prefers-color-scheme: dark)" srcset="media/margin-small-dark.svg">
    <source media="(max-width: 695px)" srcset="media/margin-small-light.svg">
    <source media="(prefers-color-scheme: dark)" srcset="media/margin-dark.svg">
    <img alt="Launch to first edit. Beak 250 ms, Zed 379 ms, VS Code 769 ms. Memory in use. Beak 174 MiB, Zed 210 MiB, VS Code 1,168 MiB. CPU time for 100 keys. Beak 317 ms, Zed 985 ms, VS Code 1,438 ms." width="840" src="media/margin-light.svg">
  </picture>
</p>

## Editing

Press <kbd>⌘ P</kbd> and type `station:29` to jump straight to line 29 of `station.rs`.
Split the editor, type with multiple carets and search across unsaved changes.
Your drafts reopen where you left off.

<p align="center"><img src="media/find.webp" width="630" alt="Go to File matching station:29 to station.rs."></p>

## Git

Review a whole patch on one page. Double-click a line to edit it, stage just that line
and commit. Copy review notes with their file names, line numbers and code.

<p align="center"><img src="media/diff.webp" width="900" alt="A split diff across two files with a review note on a changed line."></p>

## Markdown

Edit tables, tick checkboxes and review changes directly on the page.
Press <kbd>⇧ ⌘ V</kbd> to switch to the source.

<p align="center"><img src="media/page.webp" width="630" alt="A corrected time highlighted in a Markdown table."></p>

## Installation

[Download Beak for Mac](https://github.com/adamgrav/beak/releases/latest), open the disk image
and drag Beak to Applications.

To open a project from the terminal, choose **Install beak Command** in the Beak menu
and run `beak .` in the project folder.

[Manual](https://github.com/adamgrav/beak/blob/main/docs/manual.md) · [Contributing](https://github.com/adamgrav/beak/blob/main/CONTRIBUTING.md) · [MIT licence](https://github.com/adamgrav/beak/blob/main/LICENSE) · [Countermatter](https://countermatter.com/)

<sub>Written in [Blood](https://blood-lang.org/). Colours and icons from [Pierre](https://pierre.computer/)'s Diffs and Trees. Icons retain their own licences.</sub>
