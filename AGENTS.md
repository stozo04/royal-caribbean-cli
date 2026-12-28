# Working on this CLI

Read [README.md](README.md), [the machine contract](docs/MACHINE_CONTRACT.md), [API notes](docs/API_NOTES.md), [SECURITY.md](SECURITY.md) and [the skill](SKILL.md) before changing behavior.

- Keep the executable and tests in Rust. The CLI is anonymous and read-only with fixed CruiseMeter hosts and a closed list of tools. No login, browser, telemetry or remote writes.
- Keep certificate verification on. Honor managed proxy requirements and stop on denials. Network tests must stay on loopback and must never forward traffic. Keep proxy settings, enterprise CA files and raw responses out of logs and fixtures.
- Preserve integer cents, price units, public source timestamps and separation of advertised offers from observed drops.
- Keep fixtures fictional. Do not commit actual sailing selections, secret files, raw responses or local snapshots.
- Update tests, permissions, agent instructions and the contract with behavior changes. Preserve regression guards. A new local write must be explicit and documented.
- Run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` and `cargo build --locked --release`. Tests must run offline with dependencies cached. Use `actionlint` for workflow edits.
- Check [release instructions](RELEASING.md) before publishing. Push, tag, release and publish only with user authorization.
