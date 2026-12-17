# PriceVault

`kovara-price-vault` stores raw price submissions keyed by `(country_iso, category, timestamp)`.

## Bounded maintenance and resource budgets

`cleanup_submitter_index(actor, submitter, cursor, limit)` loads submission
records only for the requested page. It preserves entries outside that page,
the existing storage layout and the continuation-cursor contract. The index
vector is still read and rebuilt, so CPU and memory costs grow with index size.
See the [resource regression budgets](../../RESOURCE_BUDGETS.md) and run
`make -C Contract test-resource-cost` from the repository root.

The country-cap and expiry/deprecation errors have distinct codes. The merged
declaration assigned `49` twice and could not compile; `CountryCapExceeded`
retains `49`, and `CategoryDeprecated` uses the next unused code, `51`.

| Error | Code |
| --- | ---: |
| `CountryCapExceeded` | 49 |
| `SubmissionNotExpired` | 50 |
| `CategoryDeprecated` | 51 |

## Release checklist (CT-50)

Before releasing PriceVault changes:

- [ ] Category bounds and validation rules are unchanged or explicitly versioned/migrated.
- [ ] Read/write key layout for submissions remains compatible with existing stored data.
- [ ] Public query/submission interfaces and error behavior are backward-compatible, or breaking changes are documented.
- [ ] Tests cover accepted/rejected boundary cases for category and value inputs.
- [ ] Downstream index/consumer expectations are reviewed for any payload or semantics change.
