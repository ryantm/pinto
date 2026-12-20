# Getting started {#getting-started}

You can explore Pinto in two minutes with its built-in invented demo, then
create your own personal or company ledger in a single text file.

## 1. Try the live interactive demo

Pinto is a single Rust binary with no Node build step and no database to set up.

**With Rust (1.98 or newer and a C linker):**

```sh
cargo build --release --locked
./target/release/pinto check fixtures/demo/main.beancount
./target/release/pinto serve fixtures/demo/main.beancount
```

**With Nix:**

```sh
nix run . -- serve fixtures/demo/main.beancount
# Or enter the development shell:
nix develop
cargo run -- serve fixtures/demo/main.beancount
```

Open **`http://127.0.0.1:3000`** in your browser.

The demo uses entirely invented books for **Juniper Studio**. Use the paper tabs
along the edge (or top on mobile) to explore:

- **Balance sheet** (home page): what the studio owns and owes, and its net worth.
- **Net worth**: how net worth changed month by month.
- **Profit & loss**: monthly or quarterly income and expenses side by side.
- **Journal**: every transaction in classic debit/credit book columns, with
  search and filters.
- **Accounts**, **Documents**, and **Issues**: account balances, attached files,
  and any validation errors.

To see the demo's full historical charts, open **Adjust view** and set **As of**
to `2025-09-30` and **History** starting `2025-01-01`.

Try editing a number in `fixtures/demo/entries/january.beancount`—or adding a
new `.beancount` file in `fixtures/demo/entries/`—and save. Your browser updates
automatically. Try breaking a transaction on purpose (making two lines not add
up to zero) to see how Pinto flags the exact line without hiding the error
behind old balances.

## 2. Start your own ledger in one file

Create a plain text file called `my-books.beancount`:

```beancount
option "title" "My Finances"
option "operating_currency" "USD"

2025-01-01 open Assets:Checking USD
2025-01-01 open Equity:Opening USD
2025-01-01 open Income:Salary USD
2025-01-01 open Expenses:Food USD

2025-01-01 * "Starting balance"
  Assets:Checking      2500.00 USD
  Equity:Opening

2025-01-05 * "Paycheck"
  Assets:Checking      3000.00 USD
  Income:Salary

2025-01-07 * "Corner Market" "Groceries"
  Expenses:Food          64.50 USD
  Assets:Checking

2025-01-10 balance Assets:Checking 5435.50 USD
```

Validate it and open it in the live browser:

```sh
pinto check my-books.beancount
pinto serve my-books.beancount
```

Not sure what each line means? Read
[Plain-text accounting basics](#accounting-basics) and grab a richer starter
template from [Personal & company finance examples](#guides).

Pinto treats your ledger files as **strictly read-only**—it never edits your
files or writes hidden cache files next to them.

## 3. Useful command-line workflows

Besides the live web app, the same engine powers fast CLI commands and JSON
output for scripts or AI assistants:

```sh
# Check for typos, unbalanced entries, or statement mismatches
pinto check /path/to/ledger.beancount
pinto check /path/to/ledger.beancount --json

# Check counts & error codes only (hides paths, account names, and amounts)
pinto check /path/to/ledger.beancount --summary-only

# Query transactions or account balances as JSON
pinto entries /path/to/ledger.beancount --account Assets --limit 20
pinto balances /path/to/ledger.beancount --account Assets
pinto export /path/to/ledger.beancount
```

Exit codes are predictable for scripts and CI:
- `0`: ledger is valid
- `1`: ledger has syntax or accounting errors
- `2`: invalid CLI usage or I/O failure

Export and query commands always return JSON with a `valid` field so tools can
inspect broken ledgers instead of failing blindly.

## 4. Network access & phone receipt inbox

By default, `pinto serve` listens only on your local machine (`127.0.0.1:3000`).

- `--bind ADDR`: bind another address/port (for example on a private LAN or
  Tailscale interface).
- `--allow-host HOSTNAME`: repeatable flag to permit additional trusted `Host`
  headers (without ports); loopback names and the bound IP are already allowed.
- `--poll-ms MS`: file-change check interval (default `500` ms, minimum `100` ms).
- `--upload-dir DIR`: enable the **Documents** tab's camera/file upload form so
  you can snap receipt photos from your phone straight into an existing folder
  (never overwrites existing files, 20 MiB limit).

Pinto intentionally has no login system and never modifies ledger files over
HTTP. If you expose it beyond localhost, place it behind a trusted
authenticated reverse proxy or private VPN.
