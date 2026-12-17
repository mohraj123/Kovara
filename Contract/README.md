# Soroban Contract Workspace (CT-001)

The four Kovara Soroban contracts, as a reproducible Rust Cargo workspace:

| Contract     | Crate                  | Purpose                                                                    |
| ------------ | ---------------------- | -------------------------------------------------------------------------- |
| PriceVault   | `kovara-price-vault`   | Stores raw price submissions keyed by `(country_iso, category, timestamp)` |
| SentinelPool | `kovara-sentinel-pool` | Manages verifier staking, quorum logic, and slashing                       |
| FlowRewards  | `kovara-flow-rewards`  | Releases XLM / Stellar USDC to verified submitters and verifiers           |
| KovaraIndex  | `kovara-index`         | Aggregates verified prices into the daily `KVI` per country                |

## Bounded-call resource regression gate (CT-41)

Run `make test-resource-cost` in `Contract/`. The dedicated CI job enforces
CPU and memory ceilings for bounded PriceVault calls. See
[resource budgets](RESOURCE_BUDGETS.md) for fixtures, measured baselines,
numeric ceilings and the budget-update policy.

## Contract release compatibility checklist (CT-50)

Use this checklist for every contract release candidate. A release is ready only when every item is checked.

### Build and artifact gates
- [ ] `cargo fmt --all -- --check` passes in `Contract/`.
- [ ] `cargo build --workspace --release --target wasm32-unknown-unknown` passes in `Contract/`.
- [ ] Built WASM artifacts are the ones reviewed/released (no local uncommitted rebuild drift).

### Compatibility gates
- [ ] Storage layout changes are reviewed for backward compatibility (existing keys/variants/types remain readable, or a migration exists).
- [ ] Public contract interfaces are reviewed for breaking changes (function names/args/return types/errors/events).
- [ ] Error-code and event-shape changes are intentional and documented where consumers depend on them.
- [ ] New behavior has bounded failure modes (explicit errors, no silent truncation/overflow).

### Verification gates
- [ ] Contract tests covering changed behavior pass.
- [ ] Migration/upgrade path is documented when schema or state interpretation changes.
- [ ] Release notes include: contracts changed, compatibility impact, migration steps (if any), and rollback/mitigation plan.

### Contract-specific notes
- `flow-rewards`: keep grant/revocation accounting invariants and history pagination behavior compatible unless a migration is included.
- `sentinel-pool`: keep slash lifecycle, appeal window semantics, and governance authorization rules explicit.
- `price-vault`: preserve category-bound validation and submission/index read compatibility.
- `kovara-index`: preserve aggregation input/output compatibility for downstream consumers.
