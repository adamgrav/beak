# Copies of Blood's packages

`ui` and what goes with it, from Blood 0.0.23 (`pkg/ui`, `pkg/ui/*` and `pkg/vt`), under the [MIT licence](LICENSE).
Tests and what is for other systems than macOS are left out. A copy of `ui` has to come with all of
`ui.*`, and so with `vt`, which uses one of them.

Only `ui` and `ui.app` differ from the originals, to scroll with less work. What they draw is the same.

- One frame for each refresh of the screen. The original draws one for each event, and a trackpad sends 120 a
  second. The first after a pause is still drawn at once (`frame_held` in `mac/shell_mac.m`, `window/shell.blood`
  and `ui.app/runner.blood`).
- The glyphs of a line that is kept are read from Core Text once (`FlatLine` in `mac/metal_mac.m`).
- Colours are looked up and not computed each time (`gpu/abi.blood`, `mac/metal_mac.m`).
- Words in a line share a box when it is worked out what lies over what (`LayerBand.place` in `gpu/encode.blood`).
- Drawing that only finds out who takes an event leaves out text and rectangles (`gpu/paint_text.blood`,
  `gpu/paint_rect.blood`).
- The scale of the display is asked for by itself, without all else about it (`window_scale`).

With these, all tests of `ui` in Blood's repository pass, once the two new functions are in the list that
`window_host_tests.blood` keeps. To see the changes, from the commit that took the copies in:

```sh
git diff 458ed1d -- vendor
```
