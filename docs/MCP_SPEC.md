# Essential Space MCP Specification (Observed 2026-12-07)

Verified read-only protocol discovery against `https://mcp.essential.com/mcp`
using standard MCP OAuth 2.1 discovery (RFC 9728, RFC 8414, RFC 7591, PKCE
`S256`). Open Essential is an independent open-source client; this document
records only capabilities actually advertised by the server during `initialize`
and `tools/list`.

## 1. Transport & Protocol

- **MCP Endpoint:** `https://mcp.essential.com/mcp`
- **Transport:** HTTP `POST` JSON-RPC 2.0 (`Content-Type: application/json`,
  `Accept: application/json, text/event-stream`), returning `application/json`.
- **Negotiated Protocol Version:** `2025-06-18`
- **Server Info:** `{"name": "Essential", "version": "1.0"}`
- **Supported MCP Methods:** `initialize`, `notifications/initialized`,
  `tools/list`, `tools/call`.
- **Unsupported MCP Methods (return JSON-RPC `-32601 Method not found`):**
  `resources/list`, `resources/templates/list`, `prompts/list`.

## 2. Authentication (OAuth 2.1 + PKCE)

- **Protected Resource Metadata (RFC 9728):**
  `https://mcp.essential.com/.well-known/oauth-protected-resource/mcp`
  - `resource`: `https://mcp.essential.com/mcp`
  - `authorization_servers`: `["https://mcp.nothing.tech"]`
  - `bearer_methods_supported`: `["header"]` (`Authorization: Bearer <access_token>`)
- **Authorization Server Metadata (RFC 8414):**
  `https://mcp.nothing.tech/.well-known/oauth-authorization-server`
  - `issuer`: `https://mcp.nothing.tech` (returned as `iss` per RFC 9207)
  - `registration_endpoint`: `https://mcp.nothing.tech/oauth2/register` (RFC 7591 public client with `token_endpoint_auth_method: "none"`)
  - `authorization_endpoint`: `https://mcp.nothing.tech/oauth2/authorize` (PKCE `S256`, RFC 8707 `resource`)
  - `token_endpoint`: `https://mcp.nothing.tech/oauth2/token` (`authorization_code`, `refresh_token`; observed `expires_in: 1800` seconds)
  - `revocation_endpoint`: `https://mcp.nothing.tech/oauth2/revoke`
  - `jwks_uri`: `https://mcp.nothing.tech/oauth2/jwks`

### Advertised Scopes

| Scope | Capability |
|---|---|
| `__default__` | Baseline connection (`essential_health`) |
| `search_read` | Search recording titles, summaries, transcripts, and note text (`essential_search`) |
| `records_read` | List recordings and read AI summaries, key points, audio metadata, suggested/confirmed todos, and paged transcripts (`essential_list_records`, `essential_get_record_summary`, `essential_get_record_transcript`) |
| `notes_read` | List notes and read full note content, attachment metadata, and linked recording IDs (`essential_list_notes`, `essential_get_note`) |
| `todos_read` | List confirmed todos, statuses, priorities, and floating local deadlines (`essential_list_todos`) |
| `todos_write` | Create confirmed todos, accept AI suggestions, edit/reopen/complete confirmed todos (`essential_create_todo`, `essential_accept_todo_suggestion`, `essential_complete_todo`, `essential_update_todo`) |
| `todos_delete` | Soft-delete confirmed todos (`essential_delete_todo`; no restore tool) |

## 3. Verified Tools (13 Total)

### Diagnostics & Search

1. **`essential_health`** (read-only, idempotent)
   - Inputs: `{}`
   - Returns reachability and UTC server time.
2. **`essential_search`** (read-only, idempotent; requires `search_read`)
   - Inputs: `query` (string 1..=200, required; literal case-insensitive, `%`/`_` literal), `type` (`"all" | "record" | "note"`, default `"all"`), `after` (RFC3339 inclusive), `before` (RFC3339 exclusive), `limit` (1..=50, default 20), `cursor` (opaque `nextCursor`).
   - Returns matching excerpts and record/note IDs (not full content).

### Recordings (Read-Only)

3. **`essential_list_records`** (read-only, idempotent; requires `records_read`)
   - Inputs: `after`, `before`, `limit` (1..=50, default 20), `cursor`.
   - Returns newest-first IDs, titles, short AI-summary previews, statuses, and dates (no full transcripts; excludes note-only entries).
4. **`essential_get_record_summary`** (read-only, idempotent; requires `records_read`)
   - Inputs: `recordId` (UUID, required).
   - Returns complete AI summary, decisions/key points, audio metadata, pending `todoSuggestions`, and confirmed todos.
5. **`essential_get_record_transcript`** (read-only, idempotent; requires `records_read`)
   - Inputs: `recordId` (UUID, required), `offset` (int >= 0, default 0), `maxChars` (1..=20000, default 12000).
   - Returns paged Unicode character slice (`hasMore`, `nextOffset`); no audio file or timestamps.

### Notes (Read-Only)

6. **`essential_list_notes`** (read-only, idempotent; requires `notes_read`)
   - Inputs: `after`, `before`, `limit` (1..=50, default 20), `cursor`.
   - Returns newest-first `noteId`, title, short body preview, attachment count, and dates.
7. **`essential_get_note`** (read-only, idempotent; requires `notes_read`)
   - Inputs: `noteId` (UUID, required).
   - Returns full note body, attachment metadata (no file download), and linked recording IDs.

### Todos (Read + Scoped Write/Delete)

8. **`essential_list_todos`** (read-only, idempotent; requires `todos_read`)
   - Inputs: `status` (`"OPEN" | "DONE"`), `query` (1..=200), `after`, `before`, `dueAfter` (floating local ISO `YYYY-MM-DDTHH:MM:SS`), `dueBefore` (floating local ISO), `limit` (1..=100, default 50), `cursor`.
   - Returns confirmed todos only (includes created tasks and accepted suggestions; never unaccepted AI candidates).
9. **`essential_accept_todo_suggestion`** (write, idempotent; requires `todos_write`)
   - Inputs: `recordId` (UUID, required), `suggestionId` (UUID, required).
   - Promotes a pending AI suggestion into a confirmed `OPEN` todo.
10. **`essential_complete_todo`** (write, idempotent; requires `todos_write`)
    - Inputs: `todoId` (UUID, required).
    - Marks an existing confirmed todo `DONE`.
11. **`essential_create_todo`** (write, idempotent; requires `todos_write`)
    - Inputs: `content` (1..=500, required), `idempotencyKey` (UUID, required; becomes the todo ID, reused on retries), `priority` (`"HIGH" | "MEDIUM" | "LOW"`, default `"MEDIUM"`), `dueDate` (nullable floating local `YYYY-MM-DDTHH:MM:SS`), `dueHint` (nullable string 1..=200), `recordId` (nullable owned recording UUID).
12. **`essential_update_todo`** (write, idempotent, destructiveHint=true; requires `todos_write`)
    - Inputs: `todoId` (UUID, required), `expectedUpdatedAt` (RFC3339 copied verbatim from latest read, required; `409` on concurrent edit), optional `content`, `priority`, `dueDate`, `dueHint`, `status` (`"OPEN" | "DONE"`).
13. **`essential_delete_todo`** (write, idempotent, destructiveHint=true; requires `todos_delete`)
    - Inputs: `todoId` (UUID, required), `expectedUpdatedAt` (RFC3339, required; `409` on conflict).
    - Permanently soft-deletes a confirmed todo (no restore tool).

## 4. Explicit Server Non-Capabilities (Observed)

- No create, edit, or delete tools for recordings or notes (recordings and notes are strictly read-only via MCP).
- No binary attachment or audio download tools (metadata + text/transcripts only).
- No collections or calendar events tools advertised in v1.0.
- No MCP `resources/*` or `prompts/*` endpoints in v1.0.
