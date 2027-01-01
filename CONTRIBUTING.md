# Contributing

Bug reports are welcome. Say what you did, what happened and what you expected, with your version of
macOS, and a small file or repository that shows it if you can.

For anything larger than a small fix, open an issue first, so that no work goes to waste on something
that doesn't fit. Beak stays small: language servers and extensions are not planned.

For a pull request:

- `just check` has to pass. It checks all packages and runs the tests locally and on GitHub.
- Keep it to one change. It is merged as a single commit, named after the pull request.
- Add a test if the change can be tested without a window. Otherwise, say how you tried it.
- Update the [manual](docs/manual.md) if something works differently.

Contributions are under the [MIT licence](LICENSE).

## Building Beak

Use an Apple silicon Mac with macOS 15 or later, the Apple developer tools with Swift and Nix.
The development shell supplies Blood 0.0.30 and just.

```sh
nix develop
just check
just app
```

Open `target/Beak.app` to try the build. It shares settings and recovery data with the installed
app. For a separate test profile, build with `just review` instead. Neither build needs a
release signing key. Run `just platform` before invoking Blood directly on a fresh checkout.

`just simulate` exercises editing, window restoration and Git operations with randomized inputs.
See [the manual](docs/manual.md) for user-facing behavior and [vendor](vendor/README.md)
for changes to the UI renderer and terminal packages.
