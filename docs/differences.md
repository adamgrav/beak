# Differences from Beak in Rust

It is meant to do and look the same as Beak 0.1.2. These are the places where it doesn't yet.

- It needs macOS 15, as Blood does. The one in Rust runs on macOS 14.
- Scrolling a file or a page, startup and memory at rest are worse. [Measurements](measurements.md) has the numbers.
- The diff has no bar to scroll sideways with. It does scroll sideways.
- VoiceOver gets less: each part of the window has one description, the small buttons in the diff ("+", stage,
  discard, unfold) can't be reached one by one, and diagrams have no text of their own.
- A diagram doesn't light up the line under the pointer. One wider than the page is made smaller first, down
  to three quarters.
- A picture shown large can't be pinched on the trackpad, and doesn't glide on after a swipe.
- SVG files show without the filters for noise, lighting, displacement, tiles and convolution, and without
  animations, text along a curve and HTML inside. Compressed ones (`.svgz`) don't show.
- Marks around single words in the diff have square corners.

`packages/mac` changes a few things that Blood 0.0.23 does with a window on macOS, as the app runs. Its
`ui` is a [changed copy](../vendor), which only draws with less work. The rest of Blood is used as it was released.

- Many keys at once, and long texts that are inserted, arrive whole. Blood holds 16 texts and cuts long ones.
- Quitting leaves the windows to come back. Blood closes each of them.
- With several windows the app sleeps until something happens. Blood looks sixty times a second.
- The right and middle buttons of the mouse work, the buttons of the window sit in the bar, and files can be
  opened from Finder.
