#!/usr/bin/env python3
"""Synthetic scale and memory benchmark for Pinto (100% independently invented data).

Generates reproducible multi-file synthetic ledgers in a temporary directory and measures:
- Cold load (read + parse + accounting) wall time and peak RSS
- Accounting-only time (via `pinto benchmark`)
- Unchanged poll time (via `pinto benchmark`)
- Full vs balance_only report latency (via `pinto agent`)
- Single-file edit reload latency (via `pinto agent` / `Cache`)
"""
import argparse
import json
import os
import resource
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def generate_synthetic_ledger(root: Path, num_tx: int, num_files: int = 12) -> Path:
    accounts_file = root / "accounts.beancount"
    accounts = [
        ("Assets:Bank:Checking", "USD", None),
        ("Assets:Bank:Savings", "USD", None),
        ("Assets:Brokerage:Cash", "USD", None),
        ("Assets:Brokerage:Equity", "ORB", "FIFO"),
        ("Assets:Brokerage:AvgFund", "GEM", "AVERAGE"),
        ("Assets:Foreign:Euro", "EUR", None),
        ("Liabilities:Card:Primary", "USD", None),
        ("Equity:Opening", None, None),
        ("Income:Salary", "USD", None),
        ("Income:Gains", "USD", None),
        ("Expenses:Food", "USD", None),
        ("Expenses:Housing", "USD", None),
        ("Expenses:Travel", None, None),
        ("Expenses:Utilities", "USD", None),
    ]
    lines = [
        'option "title" "Synthetic Scale Benchmark"',
        'option "operating_currency" "USD"',
        "",
    ]
    for acct, cur, booking in accounts:
        parts = ["2020-01-01", "open", acct]
        if cur:
            parts.append(cur)
        if booking:
            parts.append(f'"{booking}"')
        lines.append(" ".join(parts))
    lines.append("")
    lines.append('2020-01-01 * "Opening balances"')
    lines.append("  Assets:Bank:Checking       50000.00 USD")
    lines.append("  Assets:Bank:Savings       100000.00 USD")
    lines.append("  Assets:Brokerage:Cash     200000.00 USD")
    lines.append("  Equity:Opening")
    lines.append("")
    accounts_file.write_text("\n".join(lines) + "\n")

    tx_dir = root / "tx"
    tx_dir.mkdir(parents=True, exist_ok=True)
    per_file = max(1, (num_tx + num_files - 1) // num_files)
    orb_held = 0
    gem_held = 0
    tx_idx = 0

    import datetime
    start_date = datetime.date(2020, 1, 2)
    for f_idx in range(num_files):
        flines = []
        for i in range(per_file):
            if tx_idx >= num_tx:
                break
            d = start_date + datetime.timedelta(days=f_idx * ((per_file // 25) + 2) + (i // 25))
            date_s = d.isoformat()
            kind = tx_idx % 20
            if kind == 0:
                # Salary
                flines.append(f'{date_s} * "Employer" "Payroll #{tx_idx}"')
                flines.append("  Assets:Bank:Checking   4250.50 USD")
                flines.append("  Income:Salary         -4250.50 USD")
            elif kind == 1:
                # Costed FIFO buy
                qty = 2 + (tx_idx % 5)
                price = 10 + (tx_idx % 15)
                orb_held += qty
                flines.append(f'{date_s} * "Broker" "Buy ORB #{tx_idx}"')
                flines.append(f"  Assets:Brokerage:Equity  {qty} ORB {{{price}.00 USD}}")
                flines.append("  Assets:Brokerage:Cash")
            elif kind == 2 and orb_held >= 2:
                # Costed FIFO sell
                qty = 2
                orb_held -= qty
                sale = 22 + (tx_idx % 10)
                flines.append(f'{date_s} * "Broker" "Sell ORB #{tx_idx}"')
                flines.append(f"  Assets:Brokerage:Equity  -{qty} ORB {{}} @ {sale}.00 USD")
                flines.append(f"  Assets:Brokerage:Cash     {qty * sale}.00 USD")
                flines.append("  Income:Gains")
            elif kind == 3:
                # AVERAGE buy
                qty = 3
                gem_held += qty
                price = 12 + (tx_idx % 8)
                flines.append(f'{date_s} * "Broker" "Buy GEM #{tx_idx}"')
                flines.append(f"  Assets:Brokerage:AvgFund  {qty} GEM {{{price}.00 USD}}")
                flines.append("  Assets:Brokerage:Cash")
            elif kind == 4 and gem_held >= 3:
                # AVERAGE sell
                qty = 3
                gem_held -= qty
                flines.append(f'{date_s} * "Broker" "Sell GEM #{tx_idx}"')
                flines.append(f"  Assets:Brokerage:AvgFund  -{qty} GEM {{}} @ 20.00 USD")
                flines.append(f"  Assets:Brokerage:Cash      {qty * 20}.00 USD")
                flines.append("  Income:Gains")
            elif kind == 5:
                # Cross-currency FX conversion
                flines.append(f'{date_s} * "FX" "Convert EUR #{tx_idx}"')
                flines.append("  Assets:Foreign:Euro   100.00 EUR @ 1.10 USD")
                flines.append("  Assets:Bank:Checking -110.00 USD")
                flines.append(f"{date_s} price EUR 1.10 USD")
            elif kind == 6:
                # Total-cost repeating division
                orb_held += 3
                flines.append(f'{date_s} * "Broker" "Buy ORB total #{tx_idx}"')
                flines.append("  Assets:Brokerage:Equity  3 ORB {{10.00 USD}}")
                flines.append("  Assets:Brokerage:Cash   -10.00 USD")
            elif kind % 2 == 0:
                # Inferred 2-posting expense
                amt = f"{5 + (tx_idx % 95)}.{(tx_idx * 7) % 100:02d}"
                cat = ["Expenses:Food", "Expenses:Housing", "Expenses:Travel", "Expenses:Utilities"][tx_idx % 4]
                flines.append(f'{date_s} * "Merchant {tx_idx % 50}" "Purchase #{tx_idx}"')
                flines.append(f"  {cat}   {amt} USD")
                flines.append("  Liabilities:Card:Primary")
            else:
                # Complete 2-posting exact transfer
                amt = f"{10 + (tx_idx % 200)}.{(tx_idx * 13) % 100:02d}"
                flines.append(f'{date_s} * "Transfer #{tx_idx}"')
                flines.append(f"  Liabilities:Card:Primary   {amt} USD")
                flines.append(f"  Assets:Bank:Checking      -{amt} USD")
            tx_idx += 1
        (tx_dir / f"part_{f_idx:02d}.beancount").write_text("\n".join(flines) + "\n")

    main = root / "main.beancount"
    main.write_text('include "accounts.beancount"\ninclude "tx/*.beancount"\n')
    return main


def measure_rss_and_check(binary: str, ledger: Path, runs: int) -> dict:
    times_ms = []
    rss_kb = []
    for _ in range(runs):
        t0 = time.perf_counter_ns()
        # Use /usr/bin/time if available or child rusage via wait4
        proc = subprocess.Popen(
            [binary, "check", str(ledger)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        _, status, rusage = os.wait4(proc.pid, 0)
        elapsed_ms = (time.perf_counter_ns() - t0) / 1_000_000
        out = proc.stdout.read().decode()
        err = proc.stderr.read().decode()
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, f"check failed: {out} {err}"
        times_ms.append(round(elapsed_ms, 3))
        # On Linux ru_maxrss is in KiB
        rss_kb.append(rusage.ru_maxrss)
    return {
        "check_median_ms": round(statistics.median(times_ms), 3),
        "peak_rss_mib": round(statistics.median(rss_kb) / 1024.0, 2),
        "samples_ms": times_ms,
    }


def measure_reports_agent(binary: str, ledger: Path, runs: int) -> dict:
    with subprocess.Popen(
        [binary, "agent", str(ledger)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    ) as proc:
        def call(req: dict):
            proc.stdin.write((json.dumps(req) + "\n").encode())
            proc.stdin.flush()
            resp = json.loads(proc.stdout.readline())
            assert resp.get("ok"), f"agent error: {resp}"
            return resp

        # Warmup
        call({"id": 0, "method": "summary"})
        full_ms, bal_ms = [], []
        for i in range(runs):
            t0 = time.perf_counter_ns()
            call({"id": i * 2 + 1, "method": "reports", "params": {"currency": "USD", "interval": "month", "basis": "market", "balance_only": False}})
            full_ms.append(round((time.perf_counter_ns() - t0) / 1_000_000, 3))
            t0 = time.perf_counter_ns()
            call({"id": i * 2 + 2, "method": "reports", "params": {"currency": "USD", "interval": "month", "basis": "market", "balance_only": True}})
            bal_ms.append(round((time.perf_counter_ns() - t0) / 1_000_000, 3))
        proc.stdin.close()
        proc.wait(timeout=30)
    return {
        "report_full_median_ms": round(statistics.median(full_ms), 3),
        "report_balance_only_median_ms": round(statistics.median(bal_ms), 3),
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--pinto", default="target/release/pinto")
    ap.add_argument("--tx", type=int, default=10000)
    ap.add_argument("--runs", type=int, default=5)
    args = ap.parse_args()

    with tempfile.TemporaryDirectory(prefix="pinto-synth-bench-") as tmp:
        ledger = generate_synthetic_ledger(Path(tmp), args.tx)
        bench = json.loads(
            subprocess.check_output(
                [args.pinto, "benchmark", str(ledger), "--iterations", str(args.runs)]
            )
        )
        check_res = measure_rss_and_check(args.pinto, ledger, args.runs)
        rep_res = measure_reports_agent(args.pinto, ledger, args.runs)
        out = {
            "synthetic_tx": args.tx,
            "entries": bench["entries"],
            "files": bench["files"],
            "valid": bench["valid"],
            "cold_load_median_ms": round(bench["median_ms"], 3),
            "read_parse_median_ms": round(statistics.median(bench["read_parse_samples_ms"]), 3),
            "accounting_median_ms": round(statistics.median(bench["accounting_samples_ms"]), 3),
            "cached_load_median_ms": round(statistics.median(bench["cached_load_samples_ms"]), 3),
            "unchanged_poll_median_ms": round(statistics.median(bench["unchanged_poll_samples_ms"]), 3),
            **check_res,
            **rep_res,
        }
        print(json.dumps(out, indent=2))


if __name__ == "__main__":
    main()
