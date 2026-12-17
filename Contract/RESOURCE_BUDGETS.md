# Bounded-call resource regression tests

Run from the repository root:

```sh
make -C Contract test-resource-cost
```

The dedicated bounded-call CI job runs the same target independently of the
workspace Wasm build. It selects the
`resource_cost` tests in `price-vault/tests/history_cursor.rs` and uses
`Cargo.lock` (`soroban-sdk` 25.3.2, `soroban-env-host` 25.2.2). Any CPU or memory
ceiling violation makes the test, Make target and CI job fail. `--nocapture`
prints the operation, fixture, measured cost and allowed cost for diagnosis.

## Measurement boundary

Each sample resets the Soroban host budget immediately before **one client
invocation**, then reads CPU instructions and memory bytes before inspecting
the result. Deployment, authorization setup, seeding and result assertions are
outside that boundary. Metering must report nonzero values. The fixtures use
mock authorization, a single country/category and submitter, and deterministic
timestamps. They do not measure wall-clock time.

These are native host-metered regression budgets, **not on-chain Wasm execution
or fee estimates**. Native tests do not account for all Wasm VM execution costs.
Memory is the host's metered allocation cost, not process peak RSS. See the
[Soroban budget API](https://docs.rs/soroban-sdk/25.3.2/soroban_sdk/testutils/budget/struct.Budget.html).

## Coverage

- `get_country_history`, its `get_history_page` alias and
  `get_submitter_history` and `get_history_range_page`: empty, 50-record and
  256-record indexes; limits of
  one and the API maximum (50); first, middle, partial final and exhausted pages.
- `check_index_consistency`: the same index sizes and page boundaries, including
  a sparse page with 25 missing records.
- `cleanup_submitter_index`: empty and populated indexes, small and maximum
  pages, later and exhausted cursors, plus a page that removes 25 stale entries.
  Assertions check the shifted continuation cursor and preserve entries outside
  the requested cleanup page.
- All six APIs: zero, above-maximum and `u32::MAX` limits. The four history
  APIs also reject an unsupported cursor version within a separate budget;
  range pagination rejects an inverted timestamp range.

The read APIs load their entire stored index vector before selecting a page,
so their cost is not independent of index size. Range pagination filters the
entire timestamp index. Cleanup rebuilds the whole submitter index vector, but
only loads records within the requested page. Default Soroban invocation
resource limits remain enabled: reading all 256 records, even for a one-entry
cleanup page, would exceed the 100-entry ledger-footprint limit and fail the
test. Its separate CPU/memory ceiling also accounts for rebuilding the vector;
these tests do not promise
constant-cost cleanup or bound arbitrarily large stored indexes.

## Baselines and enforced ceilings

Measured on Linux with Rust 1.100.1 and the locked SDK/host above. Each baseline
is the maximum across the tested fixture sizes and cursor positions, including
sparse pages where applicable. CPU and memory maxima need not come from the
same invocation. Ceilings add approximately 25% headroom, rounded upward.
All units are absolute counts, not KiB/MiB or elapsed time.

| Call | Requested limit | CPU baseline | CPU ceiling | Memory baseline (bytes) | Memory ceiling (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Country history / page alias | 1 | 247,689 | 310,000 | 221,549 | 280,000 |
| Country history / page alias | 50 | 3,598,496 | 4,500,000 | 1,711,443 | 2,200,000 |
| Submitter history | 1 | 2,078,084 | 2,600,000 | 1,661,426 | 2,100,000 |
| Submitter history | 50 | 5,384,889 | 6,800,000 | 3,136,424 | 4,000,000 |
| Range history page | 1 | 649,726 | 820,000 | 509,389 | 650,000 |
| Range history page | 50 | 4,000,533 | 5,100,000 | 1,999,283 | 2,500,000 |
| Index consistency | 1 | 221,921 | 280,000 | 219,326 | 280,000 |
| Index consistency | 50 | 2,331,034 | 3,000,000 | 1,582,604 | 2,000,000 |
| Submitter cleanup | 1 | 4,926,219 | 6,200,000 | 2,499,163 | 3,200,000 |
| Submitter cleanup | 50 | 7,814,533 | 9,800,000 | 3,896,492 | 4,900,000 |
| Rejected limits, cursors and range | invalid | 33,718 | 45,000 | 44,327 | 56,000 |

The sparse-page tests use the corresponding 50-entry ceiling. Empty and
exhausted pages remain subject to the ceiling for their requested limit.

## Updating budgets

Keep numeric ceilings in the test source synchronized with this document.
Before changing a ceiling, run the locked target, inspect the operation and
fixture that regressed, and explain the cause in the PR. For a deliberate SDK
or contract change, record before/after measurements and retain explicit
headroom. Do not automatically regenerate limits from the current run or raise
them solely to make CI green. A page-size increase requires reviewing both the
fixtures and ceilings.
