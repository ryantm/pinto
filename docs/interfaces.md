# Agent and HTTP interfaces {#interfaces}

## JSON line protocol

Run `pinto agent ROOT` and write one request per line. Each response preserves the
request ID. Standard output contains only JSON protocol responses. The root and
include graph are checked before each request. Unchanged input reuses the current
snapshot; changed files trigger a new complete accounting evaluation.

```json
{"id":"first","method":"summary"}
{"id":"recent","method":"entries","params":{"account":"Assets","from":"2025-01-01","kind":"transaction","limit":25}}
{"id":"check-draft","method":"validate","params":{"text":"2025-01-01 open Assets:Example\n"}}
```

Successful responses contain `schema_version`, `id`, `ok: true`, and `result`.
Request failures contain `ok: false` and an `error` with `code` and `message`.
A successful protocol request can return an invalid ledger: check `valid` and
`diagnostics` inside a snapshot. Invalid JSON returns ID `null`.

The `capabilities` method and `pinto capabilities` expose `agent-schema.json`,
a JSON Schema for requests plus feature information. Supported methods:

| Method | Parameters | Result |
| --- | --- | --- |
| `capabilities` | None | Request schema and capabilities |
| `summary` | None | Revision, validity, title, date range, counts |
| `snapshot` | None | Complete ledger, configuration, inventories, diagnostics |
| `entries` | Filter object | Paginated entries |
| `balances` | Optional `account` | Unit balances by account and currency |
| `reports` | Optional `currency`, `as_of`, `from`, `interval`, `basis` | Balance sheet, historical net worth, and monthly/quarterly income |
| `accounts` | None | Account declarations and lifecycle |
| `diagnostics` | None | Structured diagnostics |
| `validate` | `text` | Validation snapshot for a standalone draft |

Entry filters accept `account`, `currency`, `tag`, `link`, `kind`, `from`,
`through`, `search`, `offset`, and `limit`. Account filters include descendants
on colon boundaries; dates are inclusive. Search is case-insensitive across
accounts, payees, narrations, and descriptive fields. Pages default to 100
entries and permit at most 1,000. `total` and `next_offset` support traversal.
Results are chronological. A revision identifies the entire loaded graph;
restart pagination if it changes.

Unknown parameters and invalid dates or limits are errors. `validate` accepts
up to 1 MiB of UTF-8 text and does not resolve includes or access the filesystem.
Agent request lines are limited to 2 MiB. The complete draft must include its
own account declarations. Validation never commits a draft.

Decimal numbers use JSON strings, preserving precision across tool languages.
Metadata values are typed objects (`type` and `value`). Dated entries have a
`kind` discriminator. Costs preserve per-unit/total components in parsed input;
booked postings expose resolved cost, date, and label, and total prices normalize
to per-unit prices before interpolation. Entry IDs identify a
source file and line and can change when preceding lines move.

## HTTP

`pinto serve ROOT` exposes:

| Route | Behavior |
| --- | --- |
| `GET /` | Live ledger browser |
| `GET /api/capabilities` | Request schema and capabilities |
| `GET /api/summary` | Counts, validity, and revision |
| `GET /api/snapshot` | Complete JSON snapshot |
| `GET /api/entries` | Entry filters as query parameters |
| `GET /api/balances?account=Assets` | Optional account filter |
| `GET /api/accounts` | Account declarations |
| `GET /api/diagnostics` | All diagnostics |
| `GET /api/dashboard` | Atomic browser view with entry filters |
| `GET /api/reports` | Financial reports; see the Financial reports chapter |
| `GET /api/events` | Server-sent `revision` events |
| `POST /api/validate` | JSON object with `text`; standalone validation |

SSE sends the current revision on connection, then a new event on each update.
Reconnects always receive the current state. The dashboard returns at most 100
diagnostics with the full count; the diagnostics endpoint returns the whole list.
All responses are marked `no-store`; the app uses a restrictive content security
policy and renders ledger strings as text. Document references are displayed as
data. There is no arbitrary file-download or ledger-write endpoint.

## Document uploads

Enable the Documents tab's camera and file picker by starting the server with an
existing, writable destination directory:

```sh
pinto serve /path/to/main.bean --upload-dir /path/to/inbox/
```

The tab displays the server-selected destination and lets you change the filename
before uploading. Camera capture uses the phone browser's native camera support;
browsers without capture support offer their image picker instead. Each upload
must be nonempty and at most 20 MiB. Existing files are never overwritten. Uploads
save documents only; they do not insert ledger entries or run document processing.

`GET /api/uploads` returns `schema_version`, `enabled`, `directory`, and
`max_bytes`. `POST /api/uploads?filename=receipt.pdf` accepts the file's raw bytes
and returns HTTP 201 with `schema_version`, `filename`, `directory`, and `bytes`.
Failures use the standard JSON error envelope: `upload.disabled`,
`upload.filename`, `upload.empty`, `upload.exists`, `upload.write`, or
`request.invalid` for an oversized body. Host/Origin checks apply to both routes.
Clients cannot select directories. Uploads are disabled unless configured.

For phone access, configure `--bind` and `--allow-host` as for other LAN access.
The service account must have write access to the destination. A systemd service
with a read-only ledger mount needs a writable exception for the inbox directory.
This endpoint uses the existing trusted-network access model; Pinto has no user
authentication and should not be exposed directly to the public internet.

## Journal presentation

The general journal displays each transaction and all of its postings on ruled
rows. Positive posting units appear as debits; negative posting units appear as
positive magnitudes in the credit column. Each amount includes its currency, in
full units. These columns show posting units, not cost/price weights, so a
multi-currency exchange need not have matching numeric column totals. Cost and
price annotations and expandable entry details preserve the additional context.
Unresolved amounts are explicitly marked rather than placed in either column.
Nontransaction directives remain available through the Type filter. On narrow
screens the journal table scrolls horizontally, retaining the accounting columns.
All leather and paper textures are local SVG assets; no remote assets are loaded.

Page navigation uses paper index tabs along the right edge of the book on desktop.
On mobile, the same paper tabs form a horizontal row above the page, restoring
the page’s full width. Swipe the row to reach more tabs; it scrolls away with
the page. The selected tab is brought into view when switching pages. Desktop
tabs remain reachable while scrolling, with an independently scrollable strip
on short screens. Selecting a page returns to its top. Report controls are under **Adjust view**, and journal
search/account/date controls are under **Filter entries**. The journal keeps a
short summary of the current filters visible when its controls are collapsed.
Both disclosures support keyboard and pointer input.

Switching pages adds a browser-history entry, so Back and Forward revisit tabs.
Opening or reloading Pinto and clicking the already-selected tab do not create
extra visits. Page URLs retain their fragment links, such as `#journal`.
