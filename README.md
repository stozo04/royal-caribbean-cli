# Royal Caribbean CLI

Check public pre-cruise offers for one sailing from a terminal or an agent. One Rust executable runs on a laptop, a Linux host or a container. It needs no browser, password, reservation number or API key.

[Download a release](https://github.com/stozo04/royal-caribbean-cli/releases/latest) · [ClawHub skill](https://clawhub.ai/stozo04/royal-caribbean-cli) · [JSON contract](docs/MACHINE_CONTRACT.md) · [Security](SECURITY.md)

The CLI uses [CruiseMeter’s public data for assistants](https://cruisemeter.com/ai-assistants). It is independent of Royal Caribbean and CruiseMeter. Public prices can differ from your account, loyalty offers or final checkout. Confirm with Royal Caribbean before you buy or change anything.

## First check

For example, try [Icon of the Seas on June 5, 2027](https://cruisemeter.com/sailing/2246). Substitute your own ship and departure date.

```sh
royal-caribbean-cli promotions --ship Icon --date 2027-06-05
royal-caribbean-cli promotions --ship Icon --date 2027-06-05 --json
```

The first command prints available package offers, purchase units and whole-cruise prices where available. The JSON command also returns `sailing.sailing_id`. Reuse that **public CruiseMeter ID** for future checks to skip the ship directory and calendar.

```sh
export ROYAL_CARIBBEAN_SAILING_ID=2246
royal-caribbean-cli promotions --category beverage --json
royal-caribbean-cli addons --category excursion --available --json
royal-caribbean-cli addons --query "internet" --json
```

Use `--sailing 2246` on any trip command if you prefer to pass an ID directly. A flag selection takes precedence over the exported variable. Never pass a Royal Caribbean booking number.

## Tell a sale from a price drop

```sh
royal-caribbean-cli check --sailing 2246 --dry-run --json
royal-caribbean-cli check --sailing 2246 --json
royal-caribbean-cli check --sailing 2246 --no-save --json
```

- `promotions` answers “What’s on offer now?” It shows available packages with a promotion or a lower price than onboard. Use `--category excursion` or `--category all` for tours.
- `addons` includes sold-out listings and, without filters, starting prices for additional categories. CruiseMeter returns up to the lowest-priced 50 excursions per day. See `coverage.truncated_days`.
- `check` answers “What changed since my last check?” The first run saves a local baseline. Later runs separate price drops from label changes, availability changes and new listings. `--no-save` previews the comparison without advancing it.

A lower price than onboard can still be higher than last week. Compare the same product and unit. Never apply a percentage or second-guest offer a second time. An absent offer does not prove a sellout.

The CLI does not run in the background. Invoke it from the agent when needed. To retain comparisons across container restarts, mount a private persistent volume at the CLI’s [data directory](SECURITY.md#local-state). One saved comparison per sailing is sufficient.

## Cabin fares

```sh
royal-caribbean-cli fares --sailing 2246 --cabin balcony --guests 2 --days 14 --json
royal-caribbean-cli check --sailing 2246 --fares --guests 2 --json
royal-caribbean-cli fare-drops --cabin balcony --since yesterday --limit 10 --json
```

Fares are public prices per person for the full trip for the specified number of adults sharing a cabin. They include taxes and fees. The local fare comparison uses a separate file for each occupancy. `fare-drops` covers the fleet. See [CruiseMeter’s methodology](https://cruisemeter.com/data/methodology).

## Installation

Download the archive for your OS and CPU and `SHA256SUMS` from [GitHub Releases](https://github.com/stozo04/royal-caribbean-cli/releases/latest). Verify its checksum and place the executable on your `PATH`. Linux builds target musl. The macOS and Windows archives do not carry a publisher signature.

For Linux, this example runs as your own user and checks the downloaded archive before extracting it.

```sh
(
  set -eu
  case "$(uname -m)" in
    x86_64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) echo "Build from source on this architecture" >&2; exit 1 ;;
  esac
  file="royal-caribbean-cli-linux-$arch.tar.gz"
  base=https://github.com/stozo04/royal-caribbean-cli/releases/download/v0.1.0
  work=$(mktemp -d)
  cd "$work"
  curl -fLsS --proto '=https' --proto-redir '=https' -O "$base/$file" -O "$base/SHA256SUMS"
  awk -v f="$file" '$2 == f' SHA256SUMS | sha256sum -c -
  tar -xzf "$file" royal-caribbean-cli
  install -Dm755 royal-caribbean-cli "$HOME/.local/bin/royal-caribbean-cli"
  "$HOME/.local/bin/royal-caribbean-cli" version --json
)
```

Ensure `$HOME/.local/bin` is on the agent’s `PATH`. Alternatively, use [Rust](https://rust-lang.org/install) and a native build toolchain.

```sh
cargo install --locked --git https://github.com/stozo04/royal-caribbean-cli --tag v0.1.0
```

## OpenClaw

Install the binary **on the same host as the agent**, then install the [skill](SKILL.md).

```sh
clawhub install royal-caribbean-cli
royal-caribbean-cli version --json
```

The ClawHub bundle contains instructions and reference docs. It does not install an executable, change schedules or set up accounts. Try asking your agent “Check drink package promotions on my sailing, show the per-guest amount and price for the whole cruise, and tell me when the source checked.”

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

Tests use fictional data and temporary state. See [provider notes](docs/API_NOTES.md) and [release instructions](RELEASING.md). Source is [MIT licensed](LICENSE).
