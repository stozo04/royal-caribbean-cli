# Releases

The repository is MIT licensed. ClawHub distributes its documentation-only skill under [MIT-0](https://docs.openclaw.ai/clawhub/skill-format). The skill version follows the executable release.

1. Update `Cargo.toml`, `Cargo.lock` and pinned install examples. Run the checks in [AGENTS.md](AGENTS.md), plus `cargo audit` when available. Verify the examples offline and check that no personal state is in Git. Use live examples only when permitted. Never move to another route after a denial. Make sure the public source links point at the intended repository.
2. Push the approved commit to `main`. [CI](.github/workflows/ci.yml) tests and packages Linux x86-64 and ARM64, macOS Intel and Apple silicon, and Windows x86-64. Pull requests only run checks. Publishing is manual.
3. Verify job results for the intended commit. From a clean checkout use `gh run download <run-id> --dir dist`. For a runner **capacity failure before any steps run**, the corresponding local target may be tested and built from a clean archive of the same commit. Run the full suite, Clippy and release checks for that target. Remap build paths, omit machine metadata and disclose the build environment in release notes. Resolve any real test or build failure before release. Inspect the contents and architecture of every archive and test the applicable binary. Generate `SHA256SUMS` over the five archives using just their basenames. A publishable archive contains only the executable, `README.md`, `SECURITY.md` and `LICENSE`.
4. Create the GitHub release against the tested full SHA. Include all five archives, `SHA256SUMS`, the changes and the source limitations. Verify the remote release and compare its downloaded files with the checksums.
5. Stage only `SKILL.md`, `SECURITY.md` and `docs/MACHINE_CONTRACT.md` from that commit in a clean directory. Inspect the exact file list. Keep the executable, tests, source, license text and personal state out of the skill. Substitute the tag, version, commit and change description below.

```sh
clawhub skill publish <staged-folder> --slug royal-caribbean-cli --owner stozo04 \
  --name "Royal Caribbean CLI" --version <version> --changelog "<changes>" \
  --source-repo stozo04/royal-caribbean-cli --source-commit <sha> \
  --source-ref refs/tags/<tag> --source-path . --dry-run --json
```

6. Check the [ClawHub publishing guide](https://docs.openclaw.ai/clawhub/publishing). After reviewing the dry run, repeat without `--dry-run`. Wait for the scan, inspect the public version and check files from an isolated install. Do not create duplicate versions to get around a pending review.
