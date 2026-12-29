# Blood’s macOS toolkit

The baseline comes from [Blood 0.0.26](https://github.com/anomalyco/blood/tree/5e39bf1df33b6f948a10ad29dc8060682bf0233d/pkg/ui) under the [MIT licence](LICENSE). It includes `ui`, its subpackages and `vt`. The workspace resolves the family together. Application code and the compiler use the same release.

To reproduce the baseline, run the following from the root of Beak with a clean checkout of Blood at the linked revision. The script creates the output directory, which must be new.

```sh
python3 scripts/import-ui.py /path/to/blood /tmp/beak-ui-baseline
diff -ru -x README.md /tmp/beak-ui-baseline vendor
```

The importer keeps the macOS sources, the generated ABI headers and shader library and the stubs required by the macOS link. It omits upstream test and example packages and adapts dependencies in the manifests. The rest of Blood is pinned through `package.lock`.
