# Contributing

Bug reports are welcome. Say what you did, what happened and what you expected, with your version of
macOS, and a small file or repository that shows it if you can.

For anything larger than a small fix, open an issue first, so that no work goes to waste on something
that doesn't fit. Beak stays small: language servers, extensions and tools for merge conflicts are not
planned.

For a pull request:

- `just check` has to pass. It checks the formatting and types and runs the tests, and runs on GitHub as well.
- Keep it to one change. It is merged as a single commit, named after the pull request.
- Add a test if the change can be tested without a window. Otherwise, say how you tried it.
- Update the [manual](docs/manual.md) if something works differently.

Contributions are under the [MIT licence](LICENSE).
