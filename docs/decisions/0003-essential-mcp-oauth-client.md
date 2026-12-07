# ADR-0003: Essential Space MCP Client (OAuth 2.1 PKCE, Direct JSON-RPC 2.0, OS Keyring)

- Status: accepted
- Date: 2026-12-07
- Context: Phase 6 — Live Essential Space MCP integration (see `docs/MCP_SPEC.md`)

## Decision

1. **Direct `reqwest` MCP `2025-06-18` JSON-RPC 2.0 client (instead of `rmcp`):**
   Live read-only discovery against `https://mcp.essential.com/mcp` confirmed a
   stateless HTTP `POST` JSON-RPC 2.0 transport (`application/json`) exposing
   13 `tools/*` endpoints (no SSE stream, no `resources/*`, no `prompts/*`).
   Implementing the 4 standard JSON-RPC calls (`initialize`,
   `notifications/initialized`, `tools/list`, `tools/call`) directly over
   `reqwest` keeps compile times lighter, avoids SDK churn, and gives exact
   control over OAuth `401` token refresh and `409` optimistic-concurrency
   (`expectedUpdatedAt`) errors.
2. **Standards-compliant OAuth 2.1 + PKCE (`S256`) + RFC 7591:**
   Authenticate via RFC 9728 protected-resource discovery
   (`https://mcp.essential.com/.well-known/oauth-protected-resource/mcp`),
   RFC 8414 authorization-server discovery (`https://mcp.nothing.tech`),
   RFC 7591 public native client registration (`token_endpoint_auth_method: "none"`),
   PKCE `S256` with RFC 8707 `resource`, automatic `refresh_token` rotation,
   and `/oauth2/revoke` on disconnect. Support both automatic desktop loopback
   redirect (`http://127.0.0.1:<port>/callback`) and manual callback URL paste.
3. **OS Keyring for credentials (`src/integrations` only):**
   Store OAuth session credentials (`client_id`, `access_token`, `refresh_token`,
   expiry, granted scopes) exclusively in the platform keyring via `keyring`
   (Secret Service / zbus on Linux). Never write tokens into SQLite, repo files,
   or logs.
4. **Live MCP-first rendering while pausing Phase 5 UI SQLite wiring:**
   When connected to Essential MCP, the client prioritizes and renders live data
   from `https://mcp.essential.com/mcp` with scope-gated `WorkspaceCapabilities`
   (recordings & notes read-only; todos read/write/delete per granted scopes).
   When disconnected, the app falls back honestly to local mode. Phase 5's
   completed SQLite foundation (`migrations/`, `src/database/`,
   `src/services/store.rs`) stays intact for later offline mirroring.
5. **Dependencies added to `Cargo.toml`:**
   - `reqwest 0.13` (`features = ["json", "form"]`, MIT OR Apache-2.0)
   - `keyring 4.2` (MIT OR Apache-2.0)
   - `uuid 1` (`features = ["v4"]`, MIT OR Apache-2.0 — required for `essential_create_todo.idempotencyKey` and PKCE randomness)
   - `sha2 0.11` (MIT OR Apache-2.0 — already in `Cargo.lock`; PKCE `S256`)
   - `base64 0.22` (MIT OR Apache-2.0 — already in `Cargo.lock`; PKCE base64url)
   - `url 2` (MIT OR Apache-2.0 — already in `Cargo.lock`; OAuth URL parsing)

## License compatibility

All added dependencies are `MIT OR Apache-2.0`, combining cleanly with
`GPL-3.0-or-later`.

## Consequences

- All network, OAuth, and keyring code lives strictly inside
  `src/integrations/mcp/` (Layer 4).
- `src/ui` continues importing ONLY `iced` and `src/app`; `src/app` never
  imports `reqwest`, `keyring`, or `crate::integrations`.
- Only tools actually advertised in `docs/MCP_SPEC.md` are called; unsupported
  actions (note creation/deletion, attachment downloads, collections/events)
  degrade honestly via `WorkspaceCapabilities`.
