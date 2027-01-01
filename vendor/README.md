# Blood’s macOS toolkit

The baseline comes from [Blood 0.0.30](https://github.com/anomalyco/blood/tree/c28f09053cb2fdabfd3bd6ee6aa8222ad3614309/pkg/ui) under the [MIT licence](LICENSE). It includes `ui`, its subpackages and `vt`. The workspace resolves the family together. Application code and the compiler use the same release.

To reproduce the baseline, run the following from the root of Beak with a clean checkout of Blood at the linked revision. The script creates the output directory, which must be new.

```sh
python3 scripts/import-ui.py /path/to/blood /tmp/beak-ui-baseline
diff -ru -x README.md /tmp/beak-ui-baseline vendor
```

The importer keeps the macOS sources, the generated ABI headers and shader library and the stubs required by the macOS link. It omits upstream test and example packages and adapts dependencies in the manifests. The rest of Blood is pinned through `package.lock`.

## Changes since the baseline

- `ShellCore.keep_text_on_grid` lets Beak keep code and line numbers aligned to pixels while another element animates. The scrollbar fades as before. Explicit text shifts and scaling still work. Other windows retain the default toolkit behavior.

- `vt.Scrollback.FixedLines` keeps up to 10,000 rows of history in Beak's primary terminal. The byte allowance follows the grid on resize. One extra page can hold a partly consumed head. The existing byte ceiling still applies. Wider grids can use more memory, narrower grids less. The alternate screen keeps no history. The upstream `Lines` and `Bytes` policies remain available.

- `Runner.next_prepared` lets Beak restore a new window’s placement and viewport before drawing. The macOS host checks every window’s inbox and waits on a single AppKit queue, so Beak opts into `Runner.share_events`. Individual window deadlines, display ticks and file descriptor wakes still apply.
- `Runner.with_host` lends the native window and its scene together during image uploads, pointer hit tests and input method updates. This keeps the window slots in place even during a drag. A headless test pairs two different scenes with their hosts and checks the missing-window case.
- `Runner.take_reopen` delivers a Dock reopen request once after the AppKit event batch, even if its carrying window has since closed. Beak brings back a minimized project window only when none is already visible.

- The macOS runner waits for a requested display-link tick instead of polling an animation every 16 ms. AppKit can stop the ticks for a covered window. File changes and explicit timer deadlines still wake the runner.
- `Shell.wake_at` bounds the next wait without sending a message. The regular recovery snapshot can run on time without redrawing the editor.
- While opening the initial project windows, the macOS host skips the opening animation and restores each window's AppKit policy immediately after ordering it onscreen. Panels, later windows and Dock reopen keep their usual behavior.
- The main Metal layer uses two display surfaces to shorten the queue during scrolling. Uploads still use three slots.
- `mac/metal_mac.m` draws text using the same smoothing weights as AppKit. Monochrome masks vary by luminance. Color emoji keep one shape across text colors. Labels aligned on their cap height use the original outlines. The renderer also shares a conversion table for eight-bit sRGB.
- The input pass in `paint_text.blood` and `gpu/paint_rect.blood` omits marks that cannot affect hit testing.
- `mac/shell_mac.m`, `ui_host_abi.h`, `window/core.blood`, `step.blood` and `view.blood` preserve the modifiers of a typed character and distinguish it from a commit made by an input method. This matters when a terminal program asks for the Kitty keyboard protocol.
- `mac/shell_mac.m` accepts pending text when AppKit calls [unmarkText](https://developer.apple.com/documentation/appkit/nstextinputclient/unmarktext%28%29). If the same key event inserts a following character, both land in order. An empty candidate, an Escape or another control cancels the mark. Line breaks are accepted within a multi-line insertion. [The native tests](../scripts/ime-anchor.m) check both commits in one key event, cancellation, clearing the mark in the same poll, UTF-16 selections and anchored marked ranges. They run in a headless view with the overlay suite.
- `gpu/paint_text.blood` reuses the clip of an unscaled group for opaque, start-aligned spans. Each span still validates its own bounds and updates the draw order. When the group clip is finite, the emitter intersects the two checked rectangles directly. It also retains the last point size and its encoded value. The [span test](../scripts/span-tests.blood) compares runs, clipping rectangles and overlap bounds with the general emitter across size changes, tiny and empty boxes, rounded masks and unclipped groups.
- `gpu/encode.blood` skips overlap checks that cannot raise a glyph's layer. It groups nearby bounds on the same row when they share a layer and rank and fit inside its height.
- `mac/metal_mac.m` also keeps the glyphs and positions of repeated Core Text lines, including truncated labels. Each renderer can use up to 2 MiB for these arrays. A line with over 4096 glyphs or 256 runs goes through Core Text as before. Changes to scale, face or binding clear the retained data. For simple lines up to 32 glyphs, the renderer also caches positions relative to the baseline. When the same short label appears in several columns in a single frame, up to 16 extra horizontal origins share the original line and the renderer’s 2 MiB limit. Snapped text and moving text use separate matching rules. For a moving line, the cache retains the fractional horizontal position and applies the current vertical fraction after the integer pixel offset. A label with the same horizontal origin, ink, font and atlas can skip the per-glyph clip check if its full bounds fit inside a rectangular mask. [The replay test](../scripts/glyph-replay.m) checks clipping, truncation, motion, color, weight, font eviction, atlas growth and scale changes. It compares glyph bytes with ordinary emission and rendered pixels with a renderer that skips all flat snapshots. [A test-only counter](../scripts/glyph-limits.m) totals the arrays independently while more than 6,000 labels compete for the cache.

- The upstream cursor mark occupies slot 13. The four Beak marks for accessibility, text boxes, focus and splitters occupy slots 14 to 17.
- `View.on_accessible` binds a screen reader press independently of pointer and keyboard focus. Scoped views and memoized rows rebase their message offsets. The displayed binding stores the original target so revocation, unmounting and disabling take effect before the next draw. Hidden and occluded elements cannot send a press.
- The macOS accessibility adapter merges new elements into their reading order at the next surviving sibling or row. It records those anchors while visiting each update, avoiding temporary number objects for the rest of the window. The adapter uses direct access for private properties and preserves the public AppKit methods. [The list test](../scripts/a11y-order.m) checks 8,192 partial updates against a separate array model, including repeated identifiers, removals, focus and reordering.
- `View.describe_textbox` exposes a custom editor with a bounded spoken value. The editor keeps ownership of input, selection ranges and its cursor. The macOS adapter also recognizes radio buttons and images, distinguishes control names from values and clears retired accessibility elements.

- In the prepared runner, one settled code, diff or Markdown pane can mark a wheel response as changing only the contents of its viewport. When the very next move and wheel in that batch target the same point, the runner delivers both using the previous layout. Only that handler may reuse its ancestor path. A new message, a different probe or a scene invalidation drops the path. The final wheel refreshes normally before a click or key. [The routing tests](../scripts/wheel-tests.blood) also check multiple windows, pointer movement and queued commands. [The app tests](../packages/beak/src/input_probe_tests.blood) cover preedit, stale layout, inline editing, notes and embedded diff pages.
- `window/core.blood` converts pixel-precise trackpad movement to logical points at the current UI scale. A wheel notch keeps the same logical step. The 0.0.28 notch and page flags travel with the decoded event so native scrollers can apply upstream easing. Custom wheel responders keep their own input policy.
- `View.paint_image` paints a rectangle from an uploaded texture inside an open group. It has no separate layout or input target. The encoder and layout checks apply the same placement and clipping. The split diff uses this to tile the diagonal pattern over gaps. If a picture needs the last image slot, the pattern falls back to triangle strips.

- `View.static_between_ticks` lets Beak reuse a draw prepared during input when only the display clock has advanced. The app supplies its own times for the caret and highlights. A canvas, a moving view spring, pending measurements or a change to the viewport still require a fresh draw.
- `step.blood` reserves space for both shortcuts and controls in the owner table. A window with more shortcuts than visible rows can still accept input as new controls appear.
- `View.hotkey_in` lets the app declare a native action on a specific displayed group, such as a modal picture preview. An absent, disabled or occluded group cannot handle the action.

- The splitter role exposes its width, range and increment, decrement and set actions to macOS accessibility clients. The range uses the reserved word in the native node. Adjustments travel through the window input queue and the app checks that the divider is still available before resizing.

## Checking the changes

Run `python3 scripts/check-ui.py /path/to/blood` on macOS with Blood 0.0.30 and Xcode. The script overlays the changes on a temporary copy of the exact upstream sources. It checks the macOS image table size against the two pressure tests, which fill all 1,024 slots and force eviction or reuse. The suite also exercises the wheel easing, bidi and field stop changes, plus the full upstream VT package, including resize, reflow, compression, selection, protocol and image tests. Two upstream expectations assume that all monochrome text has one weight. Beak checks those differently.

- The mixed emoji test counts new shapes separately. A new weight must upload exactly the monochrome shapes. Another frame, a change in opacity or any recoloring of the emoji must upload none.
- The polarity test allows light letters up to 16% heavier than black and expects near-white to be at least 10% heavier with font smoothing on. It retains the original 6% tolerance for the same grey on opposite backgrounds.

Pass `--stock-tests` to run the original tests against the same implementation. The two tests with the original weight assumptions are expected to report those differences.
