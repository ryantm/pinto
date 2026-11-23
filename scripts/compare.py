#!/usr/bin/env python3
"""Black-box differential checks and benchmarks; output never contains ledger values.

Requires Python with Beancount installed and a release Pinto binary. The reference
cache is disabled. No input files are modified, and raw results stay in memory.
"""
import argparse
import collections
import contextlib
import io
import json
import os
import statistics
import subprocess
import sys
import time
from decimal import Decimal


def measure(fn, repetitions, warmups=1):
    for _ in range(warmups):
        fn()
    values = []
    for _ in range(repetitions):
        start = time.perf_counter_ns()
        fn()
        values.append((time.perf_counter_ns() - start) / 1_000_000)
    return {"median_ms": round(statistics.median(values), 3), "min_ms": round(min(values), 3),
            "max_ms": round(max(values), 3), "samples_ms": [round(v, 3) for v in values]}


def run_silent(argv):
    result = subprocess.run(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
    if result.returncode not in (0, 1):
        raise RuntimeError("Tool execution failed")
    return result


def measure_paired(functions, repetitions):
    """Alternate order to reduce systematic bias from warming and drift."""
    for function in functions.values():
        function()
    samples = {name: [] for name in functions}
    for i in range(repetitions):
        names = list(functions)
        if i % 2:
            names.reverse()
        for name in names:
            start = time.perf_counter_ns()
            functions[name]()
            samples[name].append((time.perf_counter_ns() - start) / 1_000_000)
    return {name: {"median_ms": round(statistics.median(values), 3),
                   "min_ms": round(min(values), 3), "max_ms": round(max(values), 3),
                   "samples_ms": [round(v, 3) for v in values]}
            for name, values in samples.items()}


def measure_agent(binary, ledger, repetitions):
    with subprocess.Popen([binary, "agent", ledger], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
        def request():
            process.stdin.write(b'{"id":1,"method":"summary"}\n')
            process.stdin.flush()
            response = json.loads(process.stdout.readline())
            if not response.get("ok"):
                raise RuntimeError("Agent request failed")
        try:
            return measure(request, repetitions)
        finally:
            process.stdin.close()
            process.wait(timeout=30)


def clean_number(n):
    return Decimal(str(n)) if n is not None else None


def canonical_cost(cost):
    if cost is None:
        return None
    return (clean_number(cost.number), cost.currency, str(cost.date), cost.label)


def pinto_cost(cost):
    if cost is None:
        return None
    return (clean_number(cost.get("per")), cost.get("currency"), str(cost.get("date")), cost.get("label"))


def reference_value(value):
    if isinstance(value, Decimal):
        return ("decimal", value)
    if hasattr(value, "number") and hasattr(value, "currency"):
        return ("amount", clean_number(value.number), value.currency)
    if hasattr(value, "isoformat"):
        return ("date", value.isoformat())
    return value


def pinto_value(value):
    kind, item = value["type"], value.get("value")
    if kind == "number":
        return ("decimal", clean_number(item))
    if kind == "amount":
        return ("amount", clean_number(item["number"]), item["currency"])
    if kind == "date":
        return ("date", item)
    return item


def metadata(value, convert):
    return tuple(sorted((k, convert(v)) for k, v in (value or {}).items()
                        if k not in {"filename", "lineno"} and not k.startswith("__")))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ledger")
    parser.add_argument("--pinto", default="target/release/pinto")
    parser.add_argument("--baseline", help="Optional earlier Pinto binary for before/after comparisons")
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--no-benchmark", action="store_true")
    args = parser.parse_args()
    if not 1 <= args.runs <= 100:
        raise ValueError("runs out of range")
    import beancount
    from beancount import loader
    from beancount.core import data

    # Public loader initialization; bypasses both reading and writing pickle caches.
    loader.initialize(use_cache=False)

    def reference_load():
        # Plugins and diagnostics must never print private values to this tool's output.
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return loader.load_file(os.path.abspath(args.ledger))

    pinto = json.loads(run_silent([args.pinto, "export", args.ledger]).stdout)
    baseline = json.loads(run_silent([args.baseline, "export", args.ledger]).stdout) if args.baseline else None
    reference, errors, options = reference_load()
    ref_balances = collections.defaultdict(Decimal)
    ref_postings = {}
    ref_details = {}
    for entry in reference:
        if not isinstance(entry, data.Transaction):
            continue
        key = (os.path.realpath(entry.meta["filename"]), entry.meta["lineno"])
        values = []
        for p in entry.postings:
            if p.units is None:
                continue
            ref_balances[(p.account, p.units.currency)] += p.units.number
            values.append((p.account, clean_number(p.units.number), p.units.currency, canonical_cost(p.cost)))
        ref_postings[key] = collections.Counter(values)
        ref_details[key] = (
            (entry.flag, entry.payee, entry.narration, tuple(sorted(entry.tags)), tuple(sorted(entry.links)), metadata(entry.meta, reference_value)),
            collections.Counter((p.account, clean_number(p.units.number), p.units.currency, p.flag,
                                 reference_value(p.price), metadata(p.meta, reference_value))
                                for p in entry.postings if p.units is not None),
        )
    pin_balances = {(a, c): Decimal(n) for a, amounts in pinto["balances"].items() for c, n in amounts.items()}
    pin_postings = {}
    pin_details = {}
    for entry in pinto["entries"]:
        if entry["kind"] != "transaction":
            continue
        key = (os.path.realpath(entry["source"]["file"]), entry["source"]["line"])
        pin_postings[key] = collections.Counter((p["account"], clean_number(p["units"]["number"]), p["units"]["currency"], pinto_cost(p["cost"])) for p in entry["postings"])
        pin_details[key] = (
            (entry["flag"], entry["payee"], entry["narration"], tuple(sorted(entry["tags"])), tuple(sorted(entry["links"])), metadata(entry["metadata"], pinto_value)),
            collections.Counter((p["account"], clean_number(p["units"]["number"]), p["units"]["currency"], p["flag"],
                                 ("amount", clean_number(p["price"]["amount"]["number"]), p["price"]["amount"]["currency"]) if p["price"] else None,
                                 metadata(p["metadata"], pinto_value)) for p in entry["postings"]),
        )
    all_balances = set(ref_balances) | set(pin_balances)
    common = set(ref_postings) & set(pin_postings)
    ref_kinds = collections.Counter(type(e).__name__.lower() for e in reference)
    pin_kinds = collections.Counter(e["kind"] for e in pinto["entries"])
    pin_entries = {(os.path.realpath(e['source']['file']), e['source']['line']): e for e in pinto['entries'] if not e['generated']}
    posting_keys = {(os.path.realpath(p['source']['file']), p['source']['line']) for e in pinto['entries'] if e['kind'] == 'transaction' for p in e['postings']}
    diagnostic_kinds = collections.Counter()
    for diagnostic in pinto['diagnostics']:
        key = (os.path.realpath(diagnostic['source']['file']), diagnostic['source']['line'])
        kind = 'transaction_posting' if key in posting_keys else pin_entries.get(key, {}).get('kind', 'generated_document')
        diagnostic_kinds[diagnostic['code'] + ':' + kind] += 1
    mismatch_categories = collections.Counter()
    pin_transaction_map = {(os.path.realpath(e["source"]["file"]), e["source"]["line"]): e for e in pinto["entries"] if e["kind"] == "transaction"}
    for key in common:
        if ref_postings[key] == pin_postings[key]:
            continue
        postings = pin_transaction_map[key]["postings"]
        for name, predicate in [
            ("transaction_has_cost", lambda p: p["cost"] is not None),
            ("transaction_has_total_price", lambda p: p["price"] is not None and p["price"]["total"]),
            ("transaction_has_unit_price", lambda p: p["price"] is not None and not p["price"]["total"]),
            ("transaction_has_inferred_posting", lambda p: p["inferred"]),
        ]:
            if any(predicate(p) for p in postings):
                mismatch_categories[name] += 1
        left, right = list(ref_postings[key].elements()), list(pin_postings[key].elements())
        if len(left) != len(right):
            mismatch_categories['posting_count'] += 1
            continue
        for i, name in enumerate(['account', 'units_number', 'units_currency', 'cost']):
            if collections.Counter(x[i] for x in left) != collections.Counter(x[i] for x in right):
                mismatch_categories[name] += 1
        left_numbers = {(x[0], x[2]): x[1] for x in left}
        right_numbers = {(x[0], x[2]): x[1] for x in right}
        for unit_key in set(left_numbers) & set(right_numbers):
            a, b = left_numbers[unit_key], right_numbers[unit_key]
            if a is not None and b is not None and a != b:
                mismatch_categories['unit_difference_below_1e-20' if abs(a-b) < Decimal('1e-20') else 'unit_difference_at_least_1e-20'] += 1
        for i, name in enumerate(['cost_number', 'cost_currency', 'cost_date', 'cost_label']):
            if collections.Counter(x[3][i] if x[3] else None for x in left) != collections.Counter(x[3][i] if x[3] else None for x in right):
                mismatch_categories[name] += 1
    reference_documents = {(e.account, os.path.realpath(e.filename)) for e in reference if isinstance(e, data.Document)}
    extra_documents = collections.Counter()
    for e in pinto['entries']:
        if e['kind'] != 'document' or (e['account'], os.path.realpath(e['path'])) in reference_documents:
            continue
        filename = os.path.basename(e['path'])
        extra_documents['known_account' if e['account'] in pinto['accounts'] else 'unknown_account'] += 1
        extra_documents['dot_after_date' if filename[10:11] == '.' else 'other_after_date'] += 1
        if e['account'] in pinto['accounts']:
            a = pinto['accounts'][e['account']]
            if e['date'] < a['opened']: extra_documents['before_open'] += 1
            if a['closed'] and e['date'] >= a['closed']: extra_documents['after_close'] += 1
    result = {
        'diagnostic_entry_kinds': dict(diagnostic_kinds),
        'mismatch_categories': dict(mismatch_categories),
        'extra_document_categories': dict(extra_documents),
        "versions": {"beancount": beancount.__version__, "pinto": run_silent([args.pinto, "--version"]).stdout.decode().strip()},
        "reference_error_types": dict(collections.Counter(type(e).__name__ for e in errors)),
        "pinto_diagnostic_codes": dict(collections.Counter(d["code"] for d in pinto["diagnostics"])),
        "reference_entry_counts": dict(sorted(ref_kinds.items())),
        "pinto_entry_counts": dict(sorted(pin_kinds.items())),
        "comparison": {
            "account_currency_pairs": len(all_balances),
            "balance_mismatches": sum(ref_balances.get(k, Decimal(0)) != pin_balances.get(k, Decimal(0)) for k in all_balances),
            "common_transactions": len(common),
            "posting_or_cost_mismatches": sum(ref_postings[k] != pin_postings[k] for k in common),
            "transaction_header_mismatches": sum(ref_details[k][0] != pin_details[k][0] for k in common),
            "posting_price_flag_metadata_mismatches": sum(ref_details[k][1] != pin_details[k][1] for k in common),
            "reference_only_transactions": len(set(ref_postings) - set(pin_postings)),
            "pinto_only_transactions": len(set(pin_postings) - set(ref_postings)),
        },
    }
    if baseline is not None:
        result["baseline_equivalence"] = {"complete_snapshot_equal": baseline == pinto}
    if not args.no_benchmark:
        # Warm OS page cache; application caches remain disabled. Include process startup.
        result["benchmark"] = {
            "runs": args.runs, "warmups": 1, "reference_cache": False,
            "os_page_cache": "warm; not flushed",
            "pinto_validation_process": measure(lambda: run_silent([args.pinto,"check",args.ledger,"--summary-only"]),args.runs),
            "beancount_validation_process": measure(lambda: run_silent([sys.executable,"-m","beancount.scripts.check","--no-cache",args.ledger]),args.runs),
            "beancount_load_in_process": measure(reference_load,args.runs),
        }
        result["benchmark"]["pinto_in_process"] = json.loads(run_silent([args.pinto,"benchmark",args.ledger,"--iterations",str(args.runs)]).stdout)
        result["benchmark"]["pinto_agent_request"] = measure_agent(args.pinto, args.ledger, args.runs)
        if args.baseline:
            paired = measure_paired({
                "baseline_validation_process": lambda: run_silent([args.baseline, "check", args.ledger, "--summary-only"]),
                "pinto_validation_process": lambda: run_silent([args.pinto, "check", args.ledger, "--summary-only"]),
            }, args.runs)
            result["benchmark"].update(paired)
            result["benchmark"]["baseline_in_process"] = json.loads(run_silent([args.baseline, "benchmark", args.ledger, "--iterations", str(args.runs)]).stdout)
            result["benchmark"]["baseline_agent_request"] = measure_agent(args.baseline, args.ledger, args.runs)
    final_revision = json.loads(run_silent([args.pinto, "export", args.ledger]).stdout)["revision"]
    result["input_stable"] = final_revision == pinto["revision"]
    # Never add names, values, paths, dates, or raw diagnostics to this result.
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        print(json.dumps({"error": "Comparison failed", "exception_type": type(error).__name__}), file=sys.stderr)
        sys.exit(2)
