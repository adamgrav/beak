# Copies of Blood's packages

`ui` and what goes with it, from Blood 0.0.22 (`pkg/ui`, `pkg/ui/*` and `pkg/vt`), under the [MIT licence](LICENSE).
Tests and what is for other systems than macOS are left out. A copy of `ui` has to come with all of
`ui.*`, and so with `vt`, which uses one of them.

Only `ui` and `ui.app` differ from the originals, to scroll with less work. To see how:

```sh
git log -p --follow vendor/ui/mac/metal_mac.m
```
