# Vendored Highlights

- `highlights.wasm`: `dist/highlights.wasm` from the npm package `@pierre/highlights` 0.7.0, unchanged. SHA-256 `522209e3b15305ec34483a671a7b6771f3597460aff473048b64dd7377f0c4d4`.
- `LICENSE.md`: that package's license, Apache-2.0.

Nothing loads the module when the app runs. The program in `../codegen` translates it to the Blood in `../src/lexers`, which is checked in:

    cd packages/highlights/codegen
    env -u BLOOD_DB blood run -- ../vendor/highlights.wasm ../src/lexers
    env -u BLOOD_DB blood test

`just check` also runs this test. The generator is a standalone package, so it needs a separate Blood store when `BLOOD_DB` points at the main workspace. The test fails if what is checked in isn't what the module translates to. `src/lexers/runtime.blood` isn't generated: it's what the generated code calls.

To update, replace `highlights.wasm`, run the above, and copy the package's `languages.js` (names and aliases) to `src/names.blood` and its `token-types.js` to `src/token.blood`, with their kinds in `src/kind.blood`. The translator refuses a module with instructions that it doesn't know, or with new names for the languages that `codegen/src/disabled.blood` takes out.
