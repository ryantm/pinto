# Pinto tasks

## Topcoat web framework
- [x] Replace Axum with native Topcoat 0.9 routes, request context, security layers, and SSE.
- [x] Preserve API contracts and verify live updates, body limits, errors, and browser behavior.
  All 45 Rust tests, 12 statement tests, strict Clippy, real HTTP/SSE/shutdown checks,
  and desktop/mobile browser checks pass. Rust 1.98+ is documented and provided by Nix.

## Full currency amounts
- [x] Remove magnitude scaling and its display selector; show full amounts on all report lines.
  All 43 Rust tests, 12 statement tests, strict Clippy, and desktop/mobile browser checks pass.
## P&L period comparison
- [x] Put monthly or quarterly periods in adjacent columns with aligned account rows.
- [x] Keep amount formatting and Misc membership consistent across periods; preserve per-period totals and drill-down.
- [x] Verify missing accounts, material changes, partial periods, keyboard controls, and mobile scrolling.
  All 43 Rust tests, 12 statement tests, strict Clippy, and browser checks pass.
  Monthly, quarterly, and mobile synthetic screenshots reviewed.
## Financial dashboard redesign
- [x] Replace the landing page with assets, liabilities, and net worth; remove statistics cards.
- [x] Add historical valuation, net worth charts, and monthly/quarterly income and loss.
- [x] Expose decimal report results through HTTP and the agent protocol, with clear missing-price behavior.
- [x] Test report calculations, date boundaries, currencies, and browser interactions using invented data.
  All 43 Rust tests, strict Clippy, and desktop/mobile browser checks pass.
- [x] Publish and deploy final report edge-case and mobile refinements.
## Accounting document presentation
- [x] Redesign balance sheet and P&L as compact financial statements.
- [x] Use parentheses for negatives and a clearly labeled, consistent automatic magnitude.
  Magnitude scaling was subsequently removed at the owner's request; see Full currency amounts.
- [x] Group immaterial sibling accounts into an expandable Misc row without double-counting or hiding missing prices.
- [x] Verify scaling, grouping, totals, keyboard interaction, and desktop/mobile layouts with invented data.
  All 43 Rust tests, 8 statement arithmetic/grouping tests, strict Clippy, and
  desktop/mobile browser checks pass. Synthetic screenshots reviewed locally.
## Foundation
- [x] Establish independent implementation, private-data, and CC0 rules in AGENTS.md.
- [x] Add full CC0 dedication and public-documentation/provenance references.
- [x] Create an independently initialized private GitHub repository.

## Ledger language and accounting
- [x] Implement source-aware UTF-8 lexer and decimal expressions.
- [x] Parse documented dated and undated directives, annotations, and typed metadata.
- [x] Resolve recursive includes/globs with deterministic deduplication and cycle diagnostics.
- [x] Implement account validation, interpolation, cost/price weights, and tolerances.
- [x] Implement lots and booking methods, balance assertions, and padding.
- [x] Discover dated documents under declared account directories.
- [x] Document extension/option behavior and compatibility boundaries.
- [x] Add a complex synthetic demo and aggregate-only private smoke testing.
- [x] Add synthetic regressions for differences found with local executable probes.
## Interfaces
- [x] Provide JSON CLI commands and a versioned agent request/response protocol.
- [x] Provide filtered/paginated ledger and account APIs with discoverable request schema.
- [x] Build a Rust web server with journal, accounts, and diagnostic views.
- [x] Reload edits, new includes/glob matches, deletions, and renames automatically.
- [x] Test live snapshots, SSE, HTTP filters, and Host/Origin restrictions.
- [x] Inspect the running synthetic demo in a real headless browser.

## Documentation and measurement
- [x] Add usage, interface, architecture, compatibility, and development documentation.
- [x] Use ryantm/mmdoc-action with docs/toc.md, as in agenix.
- [x] Build the single-page and multi-page mmdoc site locally.
- [x] Configure private documentation artifacts and conditional GitHub Pages deployment.
- [x] Add reproducible release-build / uncached-reference timing tools.
## Continued conformance and product work
- [ ] Expand independently authored conformance cases across unusual option scoping,
  coupled interpolation, and malformed-input recovery; do not claim exhaustive parity.
- [ ] Decide and document rounding of very large (>28 significant digit) intermediate
  sums beyond the precision context used for costs, prices, and residuals.
- [ ] Add public synthetic scale benchmarks and memory/idle-watcher measurements.
- [x] Optimize unchanged-file polling with an in-memory parse cache, pruned to the current graph.
- [ ] Design optional native extension hooks; arbitrary Python plugin execution and
  a Beancount reporting/SQL clone are outside the initial scope.

## Document inbox
- [x] Add configurable document uploads with a visible server-selected destination,
  phone camera/file picker, bounded requests, exclusive creation, and synthetic HTTP regressions.
- [x] Refine the document form with responsive camera/file actions, selected-file
  details, filename editing, disabled/uploading states, and clear success/errors.
  Verified mobile overflow, synthetic upload, conflict recovery, and removal in Chromium.

## Bound-book design
- [x] Add locally generated leather grain and parchment textures, leather binding,
  paper edges, warm ink, and book-integrated controls across the web app.
- [x] Render the journal as ruled double-entry posting rows with debit/credit
  columns, credit indentation, currency units, and expandable source details.
  Chromium checks cover decimal precision, unresolved postings, detail persistence,
  and desktop/mobile layouts using entirely invented data.

- [x] Refine the book finish with near-imperceptible leather/paper grain, a lighter
  parchment ground, softer binding/page shadows, and quieter stitching and rules.

- [x] Move navigation to paper index tabs at the lower right, keep them reachable
  while scrolling, and emboss the logo into the parchment instead of a cover header.
- [x] Collapse report settings and journal filters behind discreet disclosures,
  retain a visible summary of active filters, and blend inputs into the paper.
  Browser checks cover keyboard disclosures, account drilldown, pointer navigation,
  long-page tabs at 1440/390/320px, and returning to the top when changing pages.

- [x] Explore right-edge index tabs with sideways labels and a projecting active tab.
  Reserve page space for 44px touch targets; verify keyboard/pointer access on
  desktop, 390/320px phones, and short landscape screens with a scrollable tab strip.

- [x] Restore full page width on mobile with a horizontal paper-tab row at the top
  that scrolls away with the page. Preserve desktop edge tabs and automatically
  reveal the selected mobile tab. Verified horizontal scrolling, selection, keyboard controls,
  drilldown, and scrolling at 390px and 320px with synthetic ledgers.

- [x] Make tab switches participate in browser Back/Forward history while initial
  loads, history traversal, and repeated clicks on the selected tab avoid extra
  entries. Verified native history traversal, logo navigation, reloads, and the
  active page/tab in the synthetic browser regression suite.

## Ledger and mobile performance

- [x] Scan document directories concurrently while preserving deterministic ordering.
- [x] Request the balance sheet independently, compress HTTP responses, and render report details on demand.
- [x] Exercise all six views at phone widths with the invented demo.

## Release privacy

- [x] Use invented ledger examples in published documentation and CI. Keep private
  measurements and deployment records outside the source distribution.
