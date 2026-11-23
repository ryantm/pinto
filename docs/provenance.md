# Cleanroom provenance {#provenance}

Pinto is independently authored Rust code, built from public descriptions of the
ledger language and original synthetic tests. No upstream implementation,
grammar, test suite, fixture, or architecture was imported or translated.
Beancount is used only as a local executable reference for comparisons expressly
authorized by the owner. Its source is not a project dependency.

This is a documented independent-implementation workflow, not a formally
separated two-team cleanroom certification. During initial documentation research,
a search engine unexpectedly returned upstream snippets about booking-method
names and metadata stacks. Those search results were not opened as source files
or used to copy code; Pinto's typed model and stack parser had already been
written. Consequently this project does not claim absolute absence of incidental
source exposure. Future work must follow the stricter documentation-only research
boundary in `AGENTS.md` and avoid source-result searches.

Private reference data is inspected only with local aggregate tooling. Public
examples, identifiers, amounts, dates, and descriptions are invented rather than
redacted versions of private records. Differential outputs are kept in process
memory. Only measurements from independently invented examples may be published.

Public behavioral references, accessed 2026-10-02:

- [Language syntax](https://beancount.github.io/docs/beancount_language_syntax/)
- [Options reference](https://beancount.github.io/docs/beancount_options_reference/)
- [Inventories](https://beancount.github.io/docs/how_inventories_work/)
- [Precision and tolerances](https://beancount.github.io/docs/precision_tolerances/)
- [Inventory booking design discussion](https://beancount.github.io/docs/a_proposal_for_an_improvement_on_inventory_booking/)
- [Metadata-stack user discussion](https://groups.google.com/g/beancount/c/BL4glSx8nhM)

Older documentation and design proposals sometimes differ from current public
behavior. Synthetic executable probes resolve such differences without source
inspection. The compatibility page distinguishes implementation choices from
confirmed compatibility.
