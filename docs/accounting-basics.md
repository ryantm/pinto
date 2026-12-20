# Plain-text accounting basics {#accounting-basics}

You do not need an accounting degree or prior experience with Beancount to use
Pinto. The core idea fits on a single index card, and you can start with just a
few accounts and grow at your own pace.

## What is plain-text accounting?

Instead of storing your financial life inside a proprietary app or a fragile
spreadsheet full of hand-wired formulas, you write your transactions in ordinary
plain-text files—files you can open in any text editor, search in milliseconds,
back up anywhere, and version-control with Git.

Pinto reads those plain-text files, checks the math automatically, and turns
them into an interactive financial dashboard in your browser: a balance sheet,
net worth history, monthly and quarterly profit & loss statements, and a
searchable journal. Whenever you save a file, the browser updates on its own.

Pinto uses the widely adopted **Beancount** plain-text syntax—an open,
human-readable format—so your books are never locked into Pinto or any other
single tool.

## Why double-entry?

In a simple spreadsheet, you write down a list of expenses and hope you didn't
miss a line, double-count a credit card payment, or mistype a formula.

**Double-entry accounting** has one simple rule that eliminates almost all of
those mistakes:

> **Money never appears out of thin air and never vanishes.** Every transaction
> records both *where money came from* and *where money went*, so the lines of
> every transaction add up to zero.

Here is a real example—buying $48.50 of groceries with your debit card:

```beancount
2025-02-14 * "Corner Market" "Weekly groceries"
  Expenses:Food:Groceries    48.50 USD
  Assets:Checking           -48.50 USD
```

Look at what happened:
- `Assets:Checking` went **down** by `48.50 USD` (money left your bank account).
- `Expenses:Food:Groceries` went **up** by `48.50 USD` (you spent it on food).
- `48.50 + (-48.50) = 0`. The transaction balances!

Even better: you don't have to type the second number. Leave one line blank and
Pinto calculates it for you automatically:

```beancount
2025-02-14 * "Corner Market" "Weekly groceries"
  Expenses:Food:Groceries    48.50 USD
  Assets:Checking
```

If you accidentally type two numbers that don't balance—say `48.50` and
`-45.80`—Pinto immediately flags the exact file and line number instead of
quietly letting your totals drift.

## The five account buckets

Every account in double-entry accounting belongs to one of five top-level
categories, separated by colons (`:`) into whatever hierarchy makes sense for
your life or business:

| Category | Plain-English meaning | Examples |
| --- | --- | --- |
| **Assets** | Things you own | `Assets:Checking`, `Assets:Savings`, `Assets:Retirement`, `Assets:Receivable` |
| **Liabilities** | Things you owe | `Liabilities:CreditCard`, `Liabilities:Mortgage`, `Liabilities:TaxesDue` |
| **Equity** | Starting balances and owner capital | `Equity:Opening`, `Equity:Owner-Contributions`, `Equity:Owner-Draws` |
| **Income** | Money coming in | `Income:Salary`, `Income:Consulting`, `Income:Interest` |
| **Expenses** | Money going out | `Expenses:Housing:Rent`, `Expenses:Food:Groceries`, `Expenses:Software` |

You can nest accounts as shallow or deep as you like (`Expenses:Food` or
`Expenses:Food:Groceries` and `Expenses:Food:Coffee`). Pinto automatically rolls
child accounts up into their parent totals on your reports.

### Why are income numbers negative?

This is the single most common surprise for newcomers, and once you see it, it
clicks forever:

```beancount
2025-02-01 * "Northstar Labs" "February paycheck"
  Assets:Checking           3200.00 USD
  Income:Salary            -3200.00 USD
```

Because every transaction sums to zero, if your bank account goes **up** by
`+3200.00 USD`, the source of that money (`Income:Salary`) has to be
`-3200.00 USD`. Think of `Income` as the reservoir that money flows *out of* and
*into* your bank account.

Similarly, when you put $60 on a credit card, `Expenses:Dining` is `+60.00` and
`Liabilities:CreditCard` is `-60.00` (you owe $60).

You never have to do mental sign gymnastics when reading your reports: Pinto's
**Balance sheet** displays liabilities as positive amounts owed, and **Profit &
loss** displays income as positive earnings.

## Five everyday building blocks

Almost everything you will ever write uses just five simple statements:

### 1. Declaring accounts (`open`) and starting balances

Tell Pinto what accounts exist before you use them. To start tracking today
without entering years of past history, record your current balances against
`Equity:Opening`:

```beancount
option "operating_currency" "USD"

2025-01-01 open Assets:Checking USD
2025-01-01 open Liabilities:CreditCard USD
2025-01-01 open Equity:Opening USD
2025-01-01 open Expenses:Food USD

2025-01-01 * "Starting balances"
  Assets:Checking            4200.00 USD
  Liabilities:CreditCard     -350.00 USD
  Equity:Opening
```

Now your net worth starts accurately at `$3,850.00` (`$4,200.00` owned minus
`$350.00` owed).

### 2. Recording transactions (`*` or `!`)

A transaction has a date, a status flag (`*` for cleared/confirmed, `!` for
pending or "check this later"), an optional payee, a description, and indented
posting lines:

```beancount
2025-01-08 * "City Power" "January electricity" #home
  Expenses:Utilities:Electric   94.20 USD
  Assets:Checking
```

Tags like `#home` or `#trip-kyoto` and links like `^inv-2025-04` let you group
related transactions across any accounts and filter them in Pinto's Journal.

### 3. Checking your work with `balance` assertions

This is plain-text accounting's superpower. Look at the ending balance on your
bank statement and add a single `balance` line:

```beancount
2025-02-01 balance Assets:Checking 4105.80 USD
```

`balance` checks the balance at the **start** of that date (so `2025-02-01`
checks everything through the end of January 31). If your recorded transactions
match the bank statement, Pinto stays quiet. If you forgot a coffee, entered a
duplicate charge, or transposed two digits, Pinto tells you the exact dollar
difference so you can fix it in seconds.

### 4. Splitting your books across files (`include`)

You don't need to keep everything in one giant file. Organize files by year,
month, or account and pull them together from a single root file:

```beancount
option "title" "Household Finances"
option "operating_currency" "USD"

include "accounts.beancount"
include "2025/*.beancount"
```

When you add a new file like `2025/03.beancount`, Pinto picks it up and updates
your browser automatically.

### 5. Optional: investments, multiple currencies, and receipts

When you are ready, the same plain-text format also handles:

- **Investments at cost**: Buy 10 shares of an index fund at $115 each with
  `10 VTI {115.00 USD}`, and later record a sale at a new market price with
  `-4 VTI {} @ 128.00 USD`. Pinto tracks your lots and calculates realized gain
  or loss automatically.
- **Market prices**: Add `2025-03-31 price VTI 128.00 USD` or
  `2025-03-31 price EUR 1.09 USD` so your balance sheet and net worth chart
  reflect current market value—with zero internet lookups.
- **Receipts and statements**: Store PDFs or photos in a folder organized by
  account name (or snap them from your phone into Pinto's Document Inbox) so
  every receipt stays linked alongside your books.

Ready to see how this looks in real life? Continue to
[Personal & company finance examples](#guides) or jump straight to
[Getting started](#getting-started).
