# Financial reports {#reports}

Pinto's web interface is organized around the three core questions most people
and businesses actually ask about their money:

- **Balance sheet** (*"What am I worth today?"*): Everything you own (`Assets`),
  everything you owe (`Liabilities`), and the difference between them (**Net
  worth**).
- **Net worth** (*"Am I moving in the right direction?"*): How your net worth
  changed from month to month or quarter to quarter.
- **Profit & loss** (*"Where did the money come from and where did it go?"*):
  Income, expenses, and net savings/profit across adjacent monthly or quarterly
  columns.

The balance sheet is Pinto's home page. It groups asset and liability accounts,
shows parent account totals, and calculates net worth as assets minus liabilities.
Liabilities are displayed as positive amounts owed. Parent subtotals are not
counted again in grand totals. Click an account to open its journal through the
selected date. Account roots follow the ledger's `name_*` options.

The Net worth view charts period-end assets minus liabilities. Profit & loss
shows income, expenses, and net income with calendar months or quarters in
adjacent columns, oldest to newest. Accounts line up across the selected history;
periods without activity show zero. Each column has its own section totals and
net income / loss. The account column stays fixed while scrolling horizontally,
including on mobile. The latest period is revealed initially; select a column
heading to highlight it. Partial periods are labeled in their column headings.

Click an amount to inspect that account's postings for that specific period, or
click the account name for the whole comparison range. Expand **Income & expense
trend** for the chart. Charts support hover and arrow-key exploration. Ledger
changes update all views automatically.

## Statement presentation

The balance sheet and P&L use a compact document layout with section subtotals
and a double rule under the final result. Negative figures appear in parentheses.
The currency is stated at the top, such as **Amounts in USD**. Every account,
line, subtotal, and total shows its full currency amount with thousands separators
and two decimal places. For example, an invented expense of 12,345 USD displays
as 12,345.00. Amounts are never divided into thousands or millions. Period tables,
chart labels, and tooltips also show full currency amounts. Very small nonzero
values display as `<0.01` (or `(<0.01)`), rather than appearing to be zero.

**Group small items** gathers at least two small sibling accounts into a
**Misc** row, collapsed initially. Each account must be below 1% of the section's
gross value, and each Misc group is capped at 5%. Gross value sums absolute
direct account balances without counting parents again. Expand the row to see every
component, or turn grouping off. Large offsetting balances are assessed by gross
size; unpriced accounts are never grouped. In a P&L comparison, Misc membership
is fixed across columns: an account must be small in every period, and the group
must meet the 5% cap separately in every period. Material activity in any column
keeps the account visible, even when its other periods are zero or offset it.
Parent values include descendants and
any direct balance, which is shown separately when expanding that parent.
Grouping never changes section totals or the API's full account list. All sums,
threshold comparisons, and decimal formatting are exact; rounding happens only for
display, so rounded components may differ slightly from a rounded total.

## Dates and valuation

- **As of** is inclusive and defaults to the server's local current date. Future
  transactions do not appear unless a future date is explicitly selected.
- **History** defaults to 12 calendar months through the selected date. Custom
  ranges can be shorter than 50 years. The first and last periods are marked
  partial when the range clips them. Empty months and quarters remain visible.
- The balance sheet includes all earlier booked transactions, including generated
  padding. Changing the history range does not discard opening balances.
- **Currency** defaults to the first `operating_currency`, or the most frequent
  posting currency when none is configured. Reports never add unlike currencies
  without a conversion.
- **Market value** uses the latest recorded `price` directives on or before each
  valuation date. No prices are fetched from the internet. Reciprocal and indirect
  conversions are supported, choosing the fewest conversion steps and resolving
  equal-length paths in currency-name order. A zero price is a valid zero value,
  but has no reciprocal conversion.
- If a position has no market conversion, its lot cost is used when that cost
  currency can be converted. The UI identifies commodities using this fallback.
  **At cost** always starts with lot cost; uncosted positions retain their units.
  The resulting currency is converted using the selected date's rates.
- Historical points never use future quotes. Prices are carried forward until
  replaced; Pinto does not assume they are fresh external market quotes.

Income is the negative of postings to income accounts; expenses retain their
posting signs. Refunds therefore reduce expenses. Values use booked posting
weights (cost, then transaction price, then units) and currency conversion at the
posting date. Asset transfers, credit-card payments, equity contributions, and
unrealized market revaluation do not count as income or expense. Net income can
therefore differ from the change in net worth.

Missing conversions produce `amount: null`, with an `unpriced` map and the
convertible `known` portion. The UI shows “Unpriced” and leaves gaps in charts,
rather than displaying incomplete values as complete totals. Financial reports
are unavailable while the ledger has validation errors; the Issues and Journal
views remain available to resolve them. Calculations use decimal arithmetic.
Floating point is used only to place chart graphics; displayed amounts round to
two decimal places in the selected currency, and the API retains full decimal strings.

## Report API

```text
GET /api/reports?as_of=2025-09-30&from=2025-01-01&interval=quarter&basis=market&currency=USD
```

The home page requests `balance_only=true` to compute the as-of balance sheet
in one pass and return an empty `periods` array. Full history is the default.

All parameters are optional. `interval` accepts `month` or `quarter`; `basis`
accepts `market` or `cost`. Unknown parameters, invalid dates, and excessive ranges
return HTTP 400. An invalid ledger returns HTTP 422 with `ledger.invalid`.

The equivalent agent request is:

```json
{"id":"quarterly","method":"reports","params":{"as_of":"2025-09-30","from":"2025-01-01","interval":"quarter","currency":"USD"}}
```

The response includes `revision`, `currency`, `as_of`, `from`, `basis`,
`balance_sheet`, and chronological `periods`. Each period contains date boundaries,
its partial-period flag, net worth, income/expense account sections, and net income.
Each section has a `total` and hierarchical rows with `account`, `label`, `depth`,
`has_children`, and `value`. A row includes descendants; sum direct postings or use
section totals instead of adding every row. Value objects expose `amount`,
`known`, `unpriced`, and `cost_fallback`.

The current response reports a single selected currency. It does not provide tax
reports, fiscal-year calendars, external price downloads, or historical daily
sampling. Monthly and calendar-quarter reporting are supported independently of
Beancount's reporting tools.
