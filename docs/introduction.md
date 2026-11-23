# Introduction {#introduction}

Pinto is an independent Rust implementation of a plain-text double-entry ledger.
It reads Beancount-format files, validates accounting, exposes structured agent
interfaces, and serves a live browser. Pinto's original code and documentation
are dedicated to the public domain under CC0-1.0.

The same engine powers all interfaces. Amounts are decimal strings in JSON.
Diagnostics have stable codes and file, line, and column locations. Editing a
ledger, adding a file matched by an include glob, renaming a file, or deleting a
file updates the browser automatically.

Pinto is under active development. Consult the compatibility page for the tested
scope and limitations. A snapshot always carries its validation status. Failed
transactions do not partially mutate inventories, and the browser calls out
incomplete balances when there are errors.

All demonstration data is invented. No personal ledger is included, and Pinto
has no telemetry, external browser assets, or automatic uploads.
