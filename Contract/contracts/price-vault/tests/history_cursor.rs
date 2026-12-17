//! #1083 CT-012 — versioned history cursor.
#![cfg(test)]

use kovara_price_vault::{Error, HistoryCursor, HISTORY_CURSOR_VERSION};

#[test]
fn round_trip_current_version() {
    let c = HistoryCursor::new(42);
    assert_eq!(c.version, HISTORY_CURSOR_VERSION);
    assert_eq!(c.validate().unwrap(), 42);
}

#[test]
fn unknown_version_rejected() {
    assert_eq!(
        HistoryCursor {
            version: 99,
            offset: 0
        }
        .validate()
        .unwrap_err(),
        Error::UnsupportedCursorVersion
    );
    assert_eq!(
        HistoryCursor {
            version: 0,
            offset: 1
        }
        .validate()
        .unwrap_err(),
        Error::UnsupportedCursorVersion
    );
}

// Native host-metered regression budgets, not estimates of on-chain Wasm fees.
// See Contract/RESOURCE_BUDGETS.md for fixtures, baselines and update policy.
mod resource_cost {
    use super::*;
    use kovara_price_vault::{
        DataKey, HistoryPage, PriceVault, PriceVaultClient, MAX_CLEANUP_PAGE_SIZE,
        MAX_CONSISTENCY_PAGE_SIZE, MAX_HISTORY_PAGE_SIZE,
    };
    use soroban_sdk::{
        testutils::{Address as _, EnvTestConfig},
        Address, Env, Symbol,
    };

    // (CPU instructions, memory bytes), for limit=1 and limit=50 respectively.
    // Calibrated with the locked SDK/host; about 25% headroom, rounded upward.
    const COUNTRY: [(u64, u64); 2] = [(310_000, 280_000), (4_500_000, 2_200_000)];
    const SUBMITTER: [(u64, u64); 2] = [(2_600_000, 2_100_000), (6_800_000, 4_000_000)];
    const RANGE: [(u64, u64); 2] = [(820_000, 650_000), (5_100_000, 2_500_000)];
    const CONSISTENCY: [(u64, u64); 2] = [(280_000, 280_000), (3_000_000, 2_000_000)];
    const CLEANUP: [(u64, u64); 2] = [(6_200_000, 3_200_000), (9_800_000, 4_900_000)];
    const REJECTED: (u64, u64) = (45_000, 56_000);

    struct Fixture {
        env: Env,
        contract: Address,
        admin: Address,
        submitter: Address,
        country: Symbol,
        category: Symbol,
    }

    impl Fixture {
        fn new(records: u32) -> Self {
            let env = Env::new_with_config(EnvTestConfig {
                capture_snapshot_at_drop: false,
            });
            env.mock_all_auths();
            let contract = env.register(PriceVault, ());
            let admin = Address::generate(&env);
            let submitter = Address::generate(&env);
            let country = Symbol::new(&env, "NG");
            let category = Symbol::new(&env, "Food");
            let client = PriceVaultClient::new(&env, &contract);
            client.initialize(&admin);
            for i in 0..records {
                client.submit(
                    &submitter,
                    &country,
                    &category,
                    &100,
                    &(1_000 + u64::from(i)),
                    &100,
                );
            }
            Self {
                env,
                contract,
                admin,
                submitter,
                country,
                category,
            }
        }

        fn client(&self) -> PriceVaultClient<'_> {
            PriceVaultClient::new(&self.env, &self.contract)
        }
    }

    fn measure<T>(
        env: &Env,
        label: &str,
        (cpu_limit, memory_limit): (u64, u64),
        call: impl FnOnce() -> T,
    ) -> T {
        // Exclude deployment, fixture writes and assertions on previous results.
        env.cost_estimate().budget().reset_default();
        let result = call();
        let budget = env.cost_estimate().budget();
        let cpu = budget.cpu_instruction_cost();
        let memory = budget.memory_bytes_cost();
        println!("{label}: cpu={cpu}/{cpu_limit}, memory={memory}/{memory_limit}");
        assert!(
            cpu > 0 && memory > 0,
            "{label}: resource metering must be active"
        );
        assert!(
            cpu <= cpu_limit,
            "{label}: CPU instructions {cpu} exceed budget {cpu_limit}"
        );
        assert!(
            memory <= memory_limit,
            "{label}: memory bytes {memory} exceed budget {memory_limit}"
        );
        result
    }

    fn assert_page(page: HistoryPage, records: u32, offset: u32, limit: u32) {
        let start = offset.min(records);
        let end = start.saturating_add(limit).min(records);
        assert_eq!(page.submissions.len(), end - start);
        assert_eq!(page.next_cursor, HistoryCursor::new(end));
        assert_eq!(page.has_more, end < records);
        for (i, submission) in page.submissions.iter().enumerate() {
            assert_eq!(submission.timestamp, 1_000 + u64::from(start) + i as u64);
            assert_eq!(submission.value, 100);
        }
    }

    #[test]
    fn history_pages_stay_within_budget() {
        for records in [0, 50, 256] {
            let f = Fixture::new(records);
            let client = f.client();
            for (offset, limit) in [
                (0, 1),
                (0, MAX_HISTORY_PAGE_SIZE),
                (100, MAX_HISTORY_PAGE_SIZE),
                (250, MAX_HISTORY_PAGE_SIZE),
                (u32::MAX, MAX_HISTORY_PAGE_SIZE),
            ] {
                let cursor = HistoryCursor::new(offset);
                for method in [
                    "get_country_history",
                    "get_history_page",
                    "get_submitter_history",
                    "get_history_range_page",
                ] {
                    let label = format!("{method} records={records} offset={offset} limit={limit}");
                    let budgets = match method {
                        "get_submitter_history" => SUBMITTER,
                        "get_history_range_page" => RANGE,
                        _ => COUNTRY,
                    };
                    let page =
                        measure(
                            &f.env,
                            &label,
                            budgets[usize::from(limit != 1)],
                            || match method {
                                "get_country_history" => client.get_country_history(
                                    &f.country,
                                    &f.category,
                                    &cursor,
                                    &limit,
                                ),
                                "get_history_page" => client.get_history_page(
                                    &f.country,
                                    &f.category,
                                    &cursor,
                                    &limit,
                                ),
                                "get_history_range_page" => client.get_history_range_page(
                                    &f.country,
                                    &f.category,
                                    &1_000,
                                    &1_255,
                                    &cursor,
                                    &limit,
                                ),
                                _ => client.get_submitter_history(&f.submitter, &cursor, &limit),
                            },
                        );
                    assert_page(page, records, offset, limit);
                }
            }
        }
    }

    #[test]
    fn consistency_pages_stay_within_budget() {
        for records in [0, 50, 256] {
            let f = Fixture::new(records);
            let client = f.client();
            for (offset, limit) in [
                (0, 1),
                (0, MAX_CONSISTENCY_PAGE_SIZE),
                (100, MAX_CONSISTENCY_PAGE_SIZE),
                (250, MAX_CONSISTENCY_PAGE_SIZE),
                (u32::MAX, MAX_CONSISTENCY_PAGE_SIZE),
            ] {
                let label = format!(
                    "check_index_consistency records={records} offset={offset} limit={limit}"
                );
                let report = measure(&f.env, &label, CONSISTENCY[usize::from(limit != 1)], || {
                    client.check_index_consistency(&f.country, &f.category, &offset, &limit)
                });
                let start = offset.min(records);
                let end = start.saturating_add(limit).min(records);
                assert_eq!(report.checked_count, end - start);
                assert_eq!(report.missing_count, 0);
                assert!(report.consistent);
                assert_eq!(report.next_cursor, end);
                assert_eq!(report.has_more, end < records);
            }
        }
    }

    #[test]
    fn cleanup_pages_stay_within_budget() {
        // Cleanup rebuilds the index vector, but must only load records inside
        // the page. Default Soroban footprint limits remain enabled.
        for records in [0, 50, 256] {
            let f = Fixture::new(records);
            let client = f.client();
            for (offset, limit) in [
                (0, 1),
                (0, MAX_CLEANUP_PAGE_SIZE),
                (100, MAX_CLEANUP_PAGE_SIZE),
                (u32::MAX, MAX_CLEANUP_PAGE_SIZE),
            ] {
                let label = format!(
                    "cleanup_submitter_index records={records} offset={offset} limit={limit}"
                );
                let report = measure(&f.env, &label, CLEANUP[usize::from(limit != 1)], || {
                    client.cleanup_submitter_index(&f.admin, &f.submitter, &offset, &limit)
                });
                let end = offset.min(records).saturating_add(limit).min(records);
                assert_eq!(report.removed_count, 0);
                assert_eq!(report.next_cursor, end);
                assert_eq!(report.has_more, end < records);
            }
        }
    }

    #[test]
    fn sparse_pages_and_cleanup_writes_stay_within_budget() {
        let f = Fixture::new(256);
        // Model expired/removed records while preserving their index entries.
        // Keep fixture writes within the default per-invocation footprint too.
        for start in (0..256).step_by(32) {
            f.env.as_contract(&f.contract, || {
                for i in (start..start + 32).step_by(2) {
                    f.env.storage().persistent().remove(&DataKey::Price(
                        f.country.clone(),
                        f.category.clone(),
                        1_000 + i,
                    ));
                }
            });
        }
        let client = f.client();
        let cursor = HistoryCursor::new(100);
        let page = measure(&f.env, "sparse country page", COUNTRY[1], || {
            client.get_country_history(&f.country, &f.category, &cursor, &MAX_HISTORY_PAGE_SIZE)
        });
        assert_eq!(page.submissions.len(), 25);
        assert_eq!(page.next_cursor, HistoryCursor::new(150));
        assert!(page.has_more);
        let page = measure(&f.env, "sparse submitter page", SUBMITTER[1], || {
            client.get_submitter_history(&f.submitter, &cursor, &MAX_HISTORY_PAGE_SIZE)
        });
        assert_eq!(page.submissions.len(), 25);
        assert_eq!(page.next_cursor, HistoryCursor::new(150));
        assert!(page.has_more);
        let report = measure(&f.env, "sparse consistency page", CONSISTENCY[1], || {
            client.check_index_consistency(
                &f.country,
                &f.category,
                &100,
                &MAX_CONSISTENCY_PAGE_SIZE,
            )
        });
        assert_eq!(report.checked_count, 50);
        assert_eq!(report.missing_count, 25);
        assert!(!report.consistent);
        assert_eq!(report.next_cursor, 150);
        assert!(report.has_more);
        let report = measure(&f.env, "cleanup removes stale entries", CLEANUP[1], || {
            client.cleanup_submitter_index(&f.admin, &f.submitter, &100, &MAX_CLEANUP_PAGE_SIZE)
        });
        assert_eq!(report.removed_count, 25);
        assert_eq!(report.next_cursor, 125);
        assert!(report.has_more);
        f.env.as_contract(&f.contract, || {
            let entries: soroban_sdk::Vec<kovara_price_vault::SubmitterEntry> = f
                .env
                .storage()
                .persistent()
                .get(&DataKey::SubmitterIndex(f.submitter.clone()))
                .unwrap();
            assert_eq!(entries.len(), 231);
            // Cleanup must leave stale entries outside the requested page alone.
            assert_eq!(entries.get(0).unwrap().timestamp, 1_000);
            assert_eq!(entries.get(100).unwrap().timestamp, 1_101);
            assert_eq!(entries.get(125).unwrap().timestamp, 1_150);
        });
    }

    #[test]
    fn rejected_pages_stay_within_budget() {
        let f = Fixture::new(256);
        let client = f.client();
        let cursor = HistoryCursor::new(0);
        for limit in [0, MAX_HISTORY_PAGE_SIZE + 1, u32::MAX] {
            let result = measure(&f.env, "invalid range page", REJECTED, || {
                client.try_get_history_range_page(
                    &f.country,
                    &f.category,
                    &1_000,
                    &1_255,
                    &cursor,
                    &limit,
                )
            });
            assert_eq!(result, Err(Ok(Error::InvalidPageSize)));
            let result = measure(&f.env, "invalid country page", REJECTED, || {
                client.try_get_country_history(&f.country, &f.category, &cursor, &limit)
            });
            assert_eq!(result, Err(Ok(Error::InvalidPageSize)));
            let result = measure(&f.env, "invalid history alias page", REJECTED, || {
                client.try_get_history_page(&f.country, &f.category, &cursor, &limit)
            });
            assert_eq!(result, Err(Ok(Error::InvalidPageSize)));
            let result = measure(&f.env, "invalid submitter page", REJECTED, || {
                client.try_get_submitter_history(&f.submitter, &cursor, &limit)
            });
            assert_eq!(result, Err(Ok(Error::InvalidPageSize)));
        }
        for limit in [0, MAX_CONSISTENCY_PAGE_SIZE + 1, u32::MAX] {
            let result = measure(&f.env, "invalid consistency page", REJECTED, || {
                client.try_check_index_consistency(&f.country, &f.category, &0, &limit)
            });
            assert_eq!(result, Err(Ok(Error::InvalidPageSize)));
        }
        for limit in [0, MAX_CLEANUP_PAGE_SIZE + 1, u32::MAX] {
            let result = measure(&f.env, "invalid cleanup page", REJECTED, || {
                client.try_cleanup_submitter_index(&f.admin, &f.submitter, &0, &limit)
            });
            assert_eq!(result, Err(Ok(Error::InvalidPageSize)));
        }
        let cursor = HistoryCursor {
            version: HISTORY_CURSOR_VERSION + 1,
            offset: 0,
        };
        let result = measure(&f.env, "invalid range cursor", REJECTED, || {
            client.try_get_history_range_page(&f.country, &f.category, &1_000, &1_255, &cursor, &1)
        });
        assert_eq!(result, Err(Ok(Error::UnsupportedCursorVersion)));
        let result = measure(&f.env, "invalid timestamp range", REJECTED, || {
            client.try_get_history_range_page(
                &f.country,
                &f.category,
                &2,
                &1,
                &HistoryCursor::new(0),
                &1,
            )
        });
        assert_eq!(result, Err(Ok(Error::InvalidRange)));
        let result = measure(&f.env, "invalid country cursor", REJECTED, || {
            client.try_get_country_history(&f.country, &f.category, &cursor, &1)
        });
        assert_eq!(result, Err(Ok(Error::UnsupportedCursorVersion)));
        let result = measure(&f.env, "invalid alias cursor", REJECTED, || {
            client.try_get_history_page(&f.country, &f.category, &cursor, &1)
        });
        assert_eq!(result, Err(Ok(Error::UnsupportedCursorVersion)));
        let result = measure(&f.env, "invalid submitter cursor", REJECTED, || {
            client.try_get_submitter_history(&f.submitter, &cursor, &1)
        });
        assert_eq!(result, Err(Ok(Error::UnsupportedCursorVersion)));
    }
}
