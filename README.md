# Royal Caribbean CLI

Check public pre-cruise offers for one sailing from a terminal or an agent. One Rust executable runs on a laptop, a Linux host or a container. It needs no browser, password, reservation number or API key.

[Download a release](https://github.com/stozo04/royal-caribbean-cli/releases/latest) · [ClawHub skill](https://clawhub.ai/stozo04/skills/royal-caribbean-cli) · [JSON contract](docs/MACHINE_CONTRACT.md) · [Security](SECURITY.md)

The CLI uses [CruiseMeter’s public data for assistants](https://cruisemeter.com/ai-assistants). It is independent of Royal Caribbean and CruiseMeter. Public prices can differ from your account, loyalty offers or final checkout. Confirm with Royal Caribbean before you buy or change anything.

## First check

On a managed server, [check proxy and certificate settings](#managed-networks) first.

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

The CLI does not run in the background. Before scheduling repeat checks, review [CruiseMeter’s access guidance](#cruisemeter-access-and-scheduled-checks). To retain comparisons across container restarts, mount a private persistent volume at the CLI’s [data directory](SECURITY.md#local-state). One saved comparison per sailing is sufficient.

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
  base=https://github.com/stozo04/royal-caribbean-cli/releases/download/v0.1.1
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
cargo install --locked --git https://github.com/stozo04/royal-caribbean-cli --tag v0.1.1
```

## OpenClaw

Put the binary on the Gateway’s PATH. [Sandboxed agents also need it in the container](https://docs.openclaw.ai/tools/skills). In the agent’s workspace, use the [OpenClaw CLI](https://docs.openclaw.ai/cli/skills) to install and check the [skill](SKILL.md).

```sh
royal-caribbean-cli version --json
openclaw skills install @stozo04/royal-caribbean-cli --version 0.1.1
openclaw skills info royal-caribbean-cli --json
```

Look for `eligible: true`. The ClawHub bundle contains instructions and reference docs. It does not install an executable, change schedules or set up accounts. Try asking your agent “Check drink package promotions on my sailing, show the per-guest amount and price for the whole cruise, and tell me when the source checked.”

## CruiseMeter access and scheduled checks

[CruiseMeter’s AI Assistants guide](https://cruisemeter.com/ai-assistants) describes anonymous price lookups through remote MCP. CruiseMeter requires an account for alerts it hosts. This CLI compares prices locally.

On December 28, 2026, CruiseMeter support explained that it blocks requests showing signs of bot evasion, bulk scraping or malicious activity. Its example involved VPN or proxy services using many residential IP addresses to evade rate limits. The reply did not describe a blanket ban on managed proxies.

**CruiseMeter did not explicitly approve this Rust client or a daily schedule.** The reply left registration requirements and request limits open. A successful lookup alone does not establish permission for recurring checks.

One `check --sailing ID` covers all listed add-ons for that sailing and skips the [ship directory and calendar](docs/API_NOTES.md#sailing-discovery). The [0.1.1 client](src/client.rs) identifies itself by name and version. A successful check normally sends four sequential HTTPS POSTs. The first two initialize MCP. The next two call `get_sailing` and `get_sailing_add_ons`.

## Managed networks

Version 0.1.1 supports HTTP and HTTPS CONNECT proxies. Keep the proxy and trusted CA settings supplied by your operator. Where a proxy is mandatory, ensure the **agent process** inherits `ROYAL_CARIBBEAN_REQUIRE_PROXY=1` for every invocation. This prevents a direct connection if the process loses its proxy setting.

```sh
export ROYAL_CARIBBEAN_REQUIRE_PROXY=1
royal-caribbean-cli doctor --json
```

This local check reads the route and trusted roots. It prints no proxy addresses, credentials or certificate paths. Expect `network.proxy` to be `http_connect` for an `http://` proxy in `HTTPS_PROXY`. The price connection still requires HTTPS and a verified certificate for the destination. See [proxy selection and CA files](SECURITY.md#managed-networks).

Only where approved, `royal-caribbean-cli doctor --online --json` tests the [MCP handshake](docs/API_NOTES.md#connectivity). It sends no sailing or price request. A successful handshake does not guarantee access to price tools.

In one managed environment, a separate curl diagnostic received HTTP 403 after CONNECT succeeded. A later CLI price check succeeded through the required proxy with TLS verification enabled. The cause of the earlier denial remains unknown.

- **HTTP 403 — stop.** A `proxy_connect` error means the tunnel failed. An `access_denied` error means the service or a network intermediary denied the HTTPS request. Ask the operator to verify the destination, method, time and status. Contact [CruiseMeter](https://cruisemeter.com/ai-assistants) if the operator confirms it forwarded the request.
- **HTTP 429 (`rate_limited`) — pause.** Respect the provider’s limits and avoid immediate retries.

Keep the approved route, client identity and TLS verification intact. Preserve the previous baseline. Never manufacture a baseline or interpret an access error as zero offers.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

Tests use fictional data and temporary state. Network tests require loopback sockets and never forward a request. See [provider notes](docs/API_NOTES.md) and [release instructions](RELEASING.md). Source is [MIT licensed](LICENSE).
