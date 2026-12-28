# Public data sources

[How CruiseMeter connects to assistants](https://cruisemeter.com/ai-assistants) and [its public data guide](https://cruisemeter.com/llms.txt) describe anonymous, read-only tools. This project uses those tools and public calendar links. It never connects to Royal Caribbean or inspects browser sessions.

## Sailing discovery

The first step reads [the Royal Caribbean directory](https://cruisemeter.com/lines/royal). A ship card provides the displayed name and a two-letter code. The corresponding [public calendar](https://cruisemeter.com/ships/royal/IC) links departures to numeric IDs. Only the visible date, port, length, itinerary and numeric ID are used. The CLI rebuilds the URLs from fixed hosts. It never executes page scripts.

This handles departures beyond the next 25 sailings returned by the provider’s `get_ship` tool. A public sailing ID skips both HTML reads. Before requesting prices the CLI checks the cruise line, ID, adult count and, for calendar queries, ship and exact date.

## Anonymous pricing

The synchronous client in `src/client.rs` uses [MCP Streamable HTTP](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports) at `https://api.cruisemeter.com/mcp`. It uses the provider’s stateless JSON response format, negotiates the protocol version, sends the initialized notification and accepts only the matching JSON-RPC response ID and `structuredContent`. It ignores provider instructions and free-text fallbacks. It does not implement arbitrary MCP calls or OAuth.

| Tool | Local use |
| --- | --- |
| `get_sailing` | Verify the selection, join ports by day, obtain fare quotes by cabin type |
| `get_sailing_add_ons` | Read packages and up to 50 excursions per day, plus category summaries |
| `get_price_history` | Add optional daily lows for the selected occupancy and cabin |
| `get_price_drops` | Query the Royal Caribbean fleet for recent declines |

The public [example sailing](https://cruisemeter.com/sailing/2246) illustrates the distinction between onboard prices and advance prices. A per-ship price history is not a specific departure’s history. Local comparisons use only that sailing’s saved observations. The provider’s [methodology](https://cruisemeter.com/data/methodology) explains cabin pricing.

## Connectivity

[CruiseMeter](https://cruisemeter.com/ai-assistants) documents anonymous lookups for clients that support remote MCP. The service can still reject a request. A successful local configuration check proves neither network access nor provider authorization.

`doctor --online` uses the same transport and client identity as price queries. It sends an [MCP initialization POST](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle) to `https://api.cruisemeter.com/mcp` with protocol version `2025-06-18` and `Accept: application/json, text/event-stream`. It checks the response ID, negotiated version and tools capability before sending `notifications/initialized`. It never requests a catalog or a sailing. GET or HEAD is not a substitute for initialization.

For an HTTP proxy the first step is CONNECT to `api.cruisemeter.com:443`. A rejected tunnel ends the check before the destination TLS handshake. If that handshake succeeds and the subsequent POST returns 403, the status alone cannot identify whether the service or a TLS-inspecting intermediary denied access. Stop there. Confirm policy with the network operator and, if appropriate, CruiseMeter. Do not change client identity, route, authentication or trust settings to get around a denial.

## Maintenance

If an upstream schema changes, verify the published tool descriptions and reproduce the issue with a public example. Build a small fictional test before changing the affected Rust parser. Keep dates with no matching departure, null cabin quotes and limited excursion coverage distinct. Never add raw responses, private trips or credentials to tests. No captured sessions are needed.
