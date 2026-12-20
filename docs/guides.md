# Personal & company finance examples {#guides}

Every ledger below is **100% invented** and ready to copy, save as a
`.beancount` file, and open directly with `pinto serve`. Use them as templates
for your own personal finances or small business books.

---

## Tracking personal finances

### Why do this for your household?

Most personal finance apps either break when a bank changes its login screen,
lock years of history behind a subscription, misclassify transfers as income, or
make it surprisingly hard to answer simple questions like:

- *"What is our actual net worth today across bank accounts, credit cards, loans, and investments?"*
- *"How much did we spend on groceries, dining, and travel each month over the last year?"*
- *"If we pay off a credit card or move money to savings, why did my app claim we spent extra money?"*
- *"Will we still be able to read our financial records 20 years from now?"*

With plain-text files and Pinto, your answers are exact, private, offline, and
verified against your actual bank statements.

### Recommended personal folder layout

Start simple—one file is totally fine for your first few months. As your history
grows, split it into clean pieces:

```text
finances/
  main.beancount         # options + include statements
  accounts.beancount     # account declarations + starting balances
  2025/
    01-january.beancount
    02-february.beancount
  documents/             # optional statements and receipt PDFs
```

### Complete personal finance example

Save the following as `personal.beancount` and run
`pinto serve personal.beancount`:

```beancount
; Invented household ledger example
option "title" "Rivera Household"
option "operating_currency" "USD"

; 1. Declare the accounts you actually use
2025-01-01 open Assets:Bank:Checking       USD
2025-01-01 open Assets:Bank:Savings        USD
2025-01-01 open Assets:Investments:Index   VTI "FIFO"
2025-01-01 open Liabilities:Card:Sapphire  USD
2025-01-01 open Equity:Opening             USD
2025-01-01 open Income:Salary              USD
2025-01-01 open Income:Interest            USD
2025-01-01 open Expenses:Housing:Rent      USD
2025-01-01 open Expenses:Food:Groceries    USD
2025-01-01 open Expenses:Food:Dining       USD
2025-01-01 open Expenses:Taxes:Federal     USD
2025-01-01 open Expenses:Utilities         USD

; 2. Record starting balances on day one (no need to enter past years)
2025-01-01 * "Opening balances"
  Assets:Bank:Checking             3800.00 USD
  Assets:Bank:Savings             14500.00 USD
  Liabilities:Card:Sapphire        -420.00 USD
  Equity:Opening

; 3. Paycheck with tax withholding (multi-line transaction)
2025-01-03 * "Cascade Health" "Biweekly paycheck"
  Assets:Bank:Checking             2650.00 USD
  Expenses:Taxes:Federal            750.00 USD
  Income:Salary                   -3400.00 USD

; 4. Everyday expenses (leave the payment account blank to auto-balance)
2025-01-04 * "Oakridge Apartments" "January rent"
  Expenses:Housing:Rent            1850.00 USD
  Assets:Bank:Checking

2025-01-06 * "Greenleaf Market" "Weekly groceries"
  Expenses:Food:Groceries           124.60 USD
  Liabilities:Card:Sapphire

2025-01-10 * "Noodle House" "Dinner with friends" #social
  Expenses:Food:Dining               68.40 USD
  Liabilities:Card:Sapphire

2025-01-14 * "Metro Fiber" "Home internet"
  Expenses:Utilities                 65.00 USD
  Liabilities:Card:Sapphire

; 5. Paying off the credit card is a TRANSFER, not a second expense!
2025-01-18 * "Credit card autopay"
  Liabilities:Card:Sapphire         420.00 USD
  Assets:Bank:Checking

; 6. Moving money to savings and buying an index fund
2025-01-20 * "Monthly savings transfer"
  Assets:Bank:Savings               500.00 USD
  Assets:Bank:Checking

2025-01-22 * "Brokerage" "Monthly index investment"
  Assets:Investments:Index            4 VTI {250.00 USD}
  Assets:Bank:Savings             -1000.00 USD

; 7. Savings interest + month-end market price
2025-01-31 * "Bank interest" "January savings interest"
  Assets:Bank:Savings                42.15 USD
  Income:Interest

2025-01-31 price VTI 258.00 USD

; 8. Check your math against your real bank statements!
2025-02-01 balance Assets:Bank:Checking      3680.00 USD
2025-02-01 balance Assets:Bank:Savings      14042.15 USD
2025-02-01 balance Liabilities:Card:Sapphire -258.00 USD
```

Open it in Pinto (choose an **As of** date of `2025-02-01`) and look at what you
get immediately:
- **Balance sheet**: Cash (`$17,722.15`), Investments valued at market
  (`4 VTI × $258 = $1,032.00`), Credit Card liability (`$258.00`), and exact
  Net Worth (`$18,496.15`).
- **Profit & loss**: Clean January income (`$3,442.15`), categorized expenses
  (`$2,858.00`), and net savings (`$584.15`)—without falsely counting the `$420`
  credit-card payment or `$500` savings transfer as spending.
- **Confidence**: Because all three `balance` assertions pass, you *know* no
  transaction was missed.

### A sustainable 15-minute monthly routine

You don't need to log every latte in real time. Many people do this once a week
or once a month:

1. Download your monthly bank and credit-card statements (CSV or PDF).
2. Add the month's transactions into `2025/02-february.beancount` (with
   `pinto serve` open next to your editor so mistakes show up immediately).
3. Add a `balance` line at the bottom for each account matching the statement's
   ending balance.
4. Once `pinto check` says **Valid**, review your Balance Sheet, Net Worth
   trend, and Profit & Loss columns.
5. Commit the month's changes to Git.

---

## Tracking company & freelance finances

### Why do this for a small business?

Freelancers, studios, and small companies often drown in bloated accounting
software that charges monthly per-seat fees, buries basic numbers behind opaque
menus, or makes it hard to inspect how a report was computed.

Keeping company books in plain text with Pinto gives you:

- **Clean separation of business and personal money**: Owner contributions and
  owner draws live in `Equity`, never muddying your true operating profit.
- **Instant quarterly & monthly Profit & Loss**: Compare revenue, contractor
  costs, software subscriptions, and net income side by side across months or
  quarters.
- **Project & client visibility**: Tag transactions (`#client-harbor`) or link
  invoices (`^inv-2025-001`) to see every dollar earned and spent on a specific
  client engagement.
- **Tax-time readiness**: Every transaction has a date, payee, category, optional
  receipt document, and statement-verified `balance` assertion. Export clean
  JSON or hand your readable text ledger directly to your bookkeeper or CPA.

### Recommended company folder layout

```text
company-books/
  main.beancount         # options, operating_currency, includes
  accounts.beancount     # chart of accounts
  2025/
    q1.beancount
    q2.beancount
  documents/
    Assets/
      Business/
        Checking/
          2025-01-31.statement.pdf
```

### Complete small business example

Save the following as `company.beancount` and run
`pinto serve company.beancount`:

```beancount
; Invented small studio ledger example
option "title" "Cedar & Pine Studio LLC"
option "operating_currency" "USD"

; 1. Business chart of accounts
2025-01-01 open Assets:Business:Checking       USD
2025-01-01 open Assets:Business:TaxReserve     USD
2025-01-01 open Assets:Receivable:Clients      USD
2025-01-01 open Liabilities:Card:Corporate     USD
2025-01-01 open Equity:Owner-Contributions     USD
2025-01-01 open Equity:Owner-Draws             USD
2025-01-01 open Income:Consulting              USD
2025-01-01 open Income:Retainers               USD
2025-01-01 open Expenses:Contractors           USD
2025-01-01 open Expenses:Software              USD
2025-01-01 open Expenses:Office:Rent           USD
2025-01-01 open Expenses:Insurance             USD
2025-01-01 open Expenses:Equipment             USD

; 2. Founder seeds the business checking account
2025-01-02 * "Founder capital" "Initial business funding"
  Assets:Business:Checking         10000.00 USD
  Equity:Owner-Contributions

; 3. Send a client invoice (accrual: revenue recognized when billed)
2025-01-05 * "Harbor Logistics" "Website redesign milestone 1" #client-harbor ^inv-2025-001
  Assets:Receivable:Clients         6500.00 USD
  Income:Consulting

; 4. Operating expenses across checking and corporate card
2025-01-06 * "Foundry Coworking" "January studio desk"
  Expenses:Office:Rent               850.00 USD
  Assets:Business:Checking

2025-01-08 * "Cloud Hosting Co" "Production servers"
  Expenses:Software                  140.00 USD
  Liabilities:Card:Corporate

2025-01-12 * "A. Patel Design" "Illustration contractor" #client-harbor
  Expenses:Contractors              1200.00 USD
  Assets:Business:Checking

2025-01-15 * "SmallBiz Liability" "Annual business insurance"
  Expenses:Insurance                 480.00 USD
  Liabilities:Card:Corporate

; 5. Client pays invoice #001 (moves from Receivable into Checking)
2025-01-20 * "Harbor Logistics" "Payment for invoice 2025-001" #client-harbor ^inv-2025-001
  Assets:Business:Checking          6500.00 USD
  Assets:Receivable:Clients

; 6. Monthly retainer paid directly
2025-02-01 * "Linden Goods" "February advisory retainer" #client-linden
  Assets:Business:Checking          2500.00 USD
  Income:Retainers

; 7. Set aside 30% of profit for quarterly estimated taxes (internal transfer)
2025-02-05 * "Tax reserve" "Set aside Q1 estimated tax funds"
  Assets:Business:TaxReserve        2000.00 USD
  Assets:Business:Checking

; 8. Pay off the corporate card
2025-02-10 * "Corporate card payment"
  Liabilities:Card:Corporate         620.00 USD
  Assets:Business:Checking

; 9. Owner takes a draw (Equity transfer, NOT a business expense!)
2025-02-15 * "Owner draw" "February founder distribution"
  Equity:Owner-Draws                3000.00 USD
  Assets:Business:Checking

; 10. Reconcile business accounts at month-end
2025-03-01 balance Assets:Business:Checking    11330.00 USD
2025-03-01 balance Assets:Business:TaxReserve   2000.00 USD
2025-03-01 balance Assets:Receivable:Clients       0.00 USD
2025-03-01 balance Liabilities:Card:Corporate      0.00 USD
```

Notice three habits that immediately pay off for a business:
1. **Unpaid invoices stay visible**: Between `2025-01-05` and `2025-01-20`,
   `Assets:Receivable:Clients` shows `$6,500.00` owed to you on the Balance
   Sheet—and drops to `$0.00` the day the wire lands.
2. **Owner draws don't distort profit**: Paying yourself `$3,000.00` reduces
   business cash and equity, while your Profit & Loss accurately reports true
   operating profit (`$9,000.00` revenue minus `$2,670.00` expenses =
   `$6,330.00` net income).
3. **Per-client drill-down**: Filter the Journal by `#client-harbor`—or run
   `pinto entries company.beancount --tag client-harbor`—to see every invoice,
   payment, and contractor cost tied to that client.

---

## Working with receipts and AI assistants

### Capturing receipts from your phone

Start Pinto with an inbox directory (`pinto serve main.beancount --upload-dir ./inbox/`)
on your local network to get a camera/file upload form right in the **Documents**
tab. Snap a photo of a paper receipt from your phone and it lands safely in your
folder without overwriting existing files or touching any cloud service.

### Asking questions with an AI assistant

Because your books are plain text and Pinto exposes a strict JSON interface
(`pinto agent main.beancount`), you can point a local or trusted AI coding
assistant at Pinto to ask questions like:

- *"Compare our quarterly software and contractor expenses over the last year."*
- *"Draft Beancount entries from this bank CSV and validate them with `pinto validate` before I review them."*
- *"Which accounts have missing market prices on my balance sheet?"*

Pinto computes every sum with exact decimal arithmetic and checks every draft
before anything enters your files—so you get natural-language convenience
without ever trusting an LLM to do mental arithmetic.

Ready to try it? Head to [Getting started](#getting-started) to run the live
demo or launch Pinto on one of the examples above.
