# Working on Fantasy Map Maker

## Test

```powershell
cargo clippy --release --workspace --all-targets
cargo test --release --workspace
cargo run --release -p mapmaker -- bench    # speed; run it with nothing else using the graphics card
```

GitHub runs the same checks on every push to `main` and every pull request. Its computers have no graphics card, so there `MAPMAKER_SOFTWARE=1` makes the processor draw instead, and most of the slow picture comparisons in `crates/render/tests/same_picture.rs` are skipped. Run the full set on your own computer before a release.

A feature is finished when it works in both the editor and the command line, and older maps still load.

## Release

1. Add a section for the version to `CHANGELOG.md`, and push it to `main`.
2. Tag that commit with the version number alone, and push the tag:

   ```powershell
   git tag 0.0.2
   git push origin 0.0.2
   ```

GitHub then tests, builds and publishes a release with the installer, a portable zip and their checksums. The tag sets the version inside the programs, so no other file needs changing. A tag such as `0.1.0-beta.1` is published as a pre-release.

To make the same files on your own computer, in `out/release`:

```powershell
cargo build --release --workspace
bash scripts/package.sh 0.0.1
```
