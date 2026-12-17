# PriceVault

`kovara-price-vault` stores raw price submissions keyed by `(country_iso, category, timestamp)`.

## Release checklist (CT-50)

Before releasing PriceVault changes:

- [ ] Category bounds and validation rules are unchanged or explicitly versioned/migrated.
- [ ] Read/write key layout for submissions remains compatible with existing stored data.
- [ ] Public query/submission interfaces and error behavior are backward-compatible, or breaking changes are documented.
- [ ] Tests cover accepted/rejected boundary cases for category and value inputs.
- [ ] Downstream index/consumer expectations are reviewed for any payload or semantics change.
