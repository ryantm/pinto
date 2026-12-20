# Ledger compatibility {#compatibility}

Pinto targets the documented Beancount text format. Syntax acceptance, accounting
semantics, and executable extensions are separate compatibility concerns. The
implementation is independent; its interfaces and reports are designed for
Pinto. Complete Beancount equivalence across every possible ledger is not claimed.

| Feature | Behavior |
| --- | --- |
| Dates and text | ISO dates with dashes or slashes, UTF-8, escaped and multiline strings, comments and prose headings |
| Accounts and currencies | Hierarchical Unicode account components, customizable account roots, currency symbols |
| Numbers | Signed decimal literals, thousands grouping, parentheses and `+ - * /` expressions |
| Dated directives | `open`, `close`, `commodity`, transactions/flags/`txn`, `balance`, `pad`, `note`, `document`, `price`, `event`, `query`, `custom` |
| Transactions | Optional payee/narration, flags, posting flags, metadata, tags and links |
| Metadata | String, account, currency, date, tag, boolean, decimal, amount, null; posting and directive metadata |
| Stacks | `pushtag`, `poptag`, `pushmeta`, `popmeta`, nested values local to each file |
| Includes | Recursive, relative, absolute, glob and recursive glob patterns; cycle diagnostics and deduplication |
| Costs | Per-unit `{}`, total `{{}}`, compound `#`, date, label, merge marker, omitted components (same-currency and zero-unit costed postings are rejected) |
| Prices | Per-unit `@` and signed-weight total `@@` annotations (same-currency prices are rejected to preserve single-currency double-entry conservation) |
| Inventory | Cost lots, reductions, short positions, label/date/cost selection |
| Booking | `STRICT`, `STRICT_WITH_SIZE`, `FIFO`, `LIFO`, `HIFO`, `NONE`, and average-cost merging |
| Interpolation | Missing units, currency, price, acquisition cost; a residual posting can expand across currencies |
| Balancing | Cost takes precedence over price, exact pre-normalization weight for total cost/price, currency-group residuals, inferred/explicit tolerances |
| Assertions | Beginning-of-day checks, parent account aggregation, explicit local tolerance |
| Padding | Generated balancing transactions at the pad date (with fixed-point convergence for acyclic chained pads); subsequent assertions check the result |
| Documents | Relative explicit references and automatic discovery under declared account directories |
| Options | All option text is preserved; supported accounting options apply and unsupported behavior is diagnosed |
| Plugins | Declaration and configuration preserved; execution produces an explicit unsupported-extension error |
| Queries and custom entries | Typed storage; arbitrary SQL and external custom behavior are not executed |

Opening precedes assertions. Assertions precede padding and ordinary entries.
Entries of equal date/type priority use source line numbers for ordering, with
stable load order for ties. Accounts accept postings on their closing date and
reject later ones. Documents can refer to an account outside its active date
range. Automatically discovered documents require a declared account.

## Supported options

Accounting options: `booking_method`, `name_assets`, `name_liabilities`,
`name_equity`, `name_income`, `name_expenses`, `inferred_tolerance_default`,
`default_tolerance`, `inferred_tolerance_multiplier`,
`infer_tolerance_from_cost`, and `account_rounding`.

Loader and display options: `documents`, `title`, `operating_currency`.
`plugin_processing_mode "default"` is accepted. Legacy report naming and
formatting options are retained with a warning because Pinto provides its own
reports. Unknown or unsupported semantic options are errors, not silent no-ops.

## Boundaries

- No Python plugin execution, BQL engine, importer ecosystem, or clone of the
  upstream reporting CLI. These are extension/reporting behavior rather than
  ledger syntax. Arbitrary plugin effects cannot be reproduced by parsing their
  declarations alone.
- Some exotic coupled interpolation is rejected with a structured error: more
  than one unresolved scalar in one currency group, units inferred from a total
  price without enough information to determine units.
  Providing explicit amounts resolves these cases. Broader inference remains
  tracked in `todo.md`.
- Arbitrary precision is retained in literal storage. Division, valuation weights,
  residual sums, and inventory accumulation use a 28-significant-digit half-even
  context. Exact numerical behavior for
  extremely large intermediate values remains a conformance target.
- Average-cost and explicit merge behavior are Pinto features, not a claim that
  every Beancount release implements them identically.
- Failed transactions are retained for inspection but do not affect balances.
  This failure-recovery policy can differ from the reference implementation.
- Report-oriented options do not imply that Pinto generates Beancount's closing,
  earnings, conversion, or presentation reports.

See the provenance page for public reference documents and the performance page
for local differential-check results. Tests are independently authored and use
invented data. More conformance cases should be added as discrepancies are found.
