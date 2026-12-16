//! CT-046 — KovaraIndex value bounds.
//!
//! All write paths must reject:
//! * zero values  (`value == 0`)
//! * negative values (`value < 0`)
//! * values above the fixed-point ceiling [`KVI_MAX`] (`value > KVI_MAX`)
//!
//! Valid values on the lower bound (`value == 1`) and on the upper bound
//! (`value == KVI_MAX`) must be accepted.

#![cfg(test)]

use kovara_index::{
    Error, IndexMetadata, KovaraIndex, KovaraIndexClient, KVI_MAX, MAX_CONFIDENCE_BPS,
    MAX_WEIGHTED_COMPONENTS, MAX_WEIGHT_BPS, MIN_WEIGHT_BPS, WEIGHT_SCALE,
};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    vec, Address, Env, String, Symbol, Vec,
};

fn deploy(env: &Env) -> (KovaraIndexClient<'_>, Address) {
    let id = env.register(KovaraIndex, ());
    (KovaraIndexClient::new(env, &id), Address::generate(env))
}

// ── set_daily_index ──────────────────────────────────────────────────────────

#[test]
fn set_daily_index_rejects_zero() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    assert_eq!(
        client.try_set_daily_index(&updater, &country, &1, &0),
        Err(Ok(Error::NonPositiveValue))
    );
    assert_eq!(client.get_daily_index(&country, &1), None);
}

#[test]
fn set_daily_index_rejects_negative() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    assert_eq!(
        client.try_set_daily_index(&updater, &country, &1, &-1),
        Err(Ok(Error::NonPositiveValue))
    );
    assert_eq!(client.get_daily_index(&country, &1), None);
}

#[test]
fn set_daily_index_rejects_above_ceiling() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");
    let over = KVI_MAX + 1;

    assert_eq!(
        client.try_set_daily_index(&updater, &country, &1, &over),
        Err(Ok(Error::IndexValueTooHigh))
    );
    assert_eq!(client.get_daily_index(&country, &1), None);
}

#[test]
fn set_daily_index_accepts_lower_bound() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    client.set_daily_index(&updater, &country, &1, &1);
    assert_eq!(client.get_daily_index(&country, &1), Some(1));
}

#[test]
fn set_daily_index_accepts_upper_bound() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    client.set_daily_index(&updater, &country, &1, &KVI_MAX);
    assert_eq!(client.get_daily_index(&country, &1), Some(KVI_MAX));
}

// ── set_daily_index_windowed ─────────────────────────────────────────────────

#[test]
fn windowed_rejects_zero() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    assert_eq!(
        client.try_set_daily_index_windowed(&updater, &country, &1, &0, &1_000, &2_000, &1_500),
        Err(Ok(Error::NonPositiveValue))
    );
    assert_eq!(client.get_daily_index(&country, &1), None);
}

#[test]
fn windowed_rejects_negative() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    assert_eq!(
        client.try_set_daily_index_windowed(&updater, &country, &1, &-1, &1_000, &2_000, &1_500),
        Err(Ok(Error::NonPositiveValue))
    );
    assert_eq!(client.get_daily_index(&country, &1), None);
}

#[test]
fn windowed_rejects_above_ceiling() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");
    let over = KVI_MAX + 1;

    assert_eq!(
        client.try_set_daily_index_windowed(&updater, &country, &1, &over, &1_000, &2_000, &1_500),
        Err(Ok(Error::IndexValueTooHigh))
    );
    assert_eq!(client.get_daily_index(&country, &1), None);
}

#[test]
fn windowed_accepts_lower_bound() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    client.set_daily_index_windowed(&updater, &country, &1, &1, &1_000, &2_000, &1_500);
    assert_eq!(client.get_daily_index(&country, &1), Some(1));
}

#[test]
fn windowed_accepts_upper_bound() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    client.set_daily_index_windowed(&updater, &country, &1, &KVI_MAX, &1_000, &2_000, &1_500);
    assert_eq!(client.get_daily_index(&country, &1), Some(KVI_MAX));
}

// ── CT-31 weighted aggregation: weight bounds ────────────────────────────────

#[test]
fn documented_weight_bounds() {
    assert_eq!(WEIGHT_SCALE, 10_000);
    assert_eq!(MIN_WEIGHT_BPS, 1);
    assert_eq!(MAX_WEIGHT_BPS, 10_000);
    assert_eq!(MAX_WEIGHTED_COMPONENTS, 32);
}

#[test]
fn weighted_rejects_empty_and_mismatched_inputs() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    assert_eq!(
        client.try_compute_weighted_index(&Vec::new(&env), &Vec::new(&env)),
        Err(Ok(Error::EmptyComponents))
    );
    assert_eq!(
        client.try_compute_weighted_index(&vec![&env, 100, 200], &vec![&env, 10_000u32]),
        Err(Ok(Error::ComponentLengthMismatch))
    );
}

#[test]
fn weighted_component_count_boundary() {
    let env = Env::default();
    let (client, _) = deploy(&env);

    // 32 components is the inclusive maximum: 16 × 312 + 16 × 313 = 10_000.
    let mut prices = Vec::new(&env);
    let mut weights = Vec::new(&env);
    for i in 0..MAX_WEIGHTED_COMPONENTS {
        prices.push_back(1_000);
        weights.push_back(if i < 16 { 312u32 } else { 313u32 });
    }
    assert_eq!(client.compute_weighted_index(&prices, &weights), 1_000);

    // 33 components is one too many.
    prices.push_back(1_000);
    weights.push_back(1);
    assert_eq!(
        client.try_compute_weighted_index(&prices, &weights),
        Err(Ok(Error::TooManyComponents))
    );
}

#[test]
fn weighted_weight_value_boundaries() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    let prices = vec![&env, 100i128, 200];

    // Below the minimum: a zero weight is refused, not silently dropped.
    assert_eq!(
        client.try_compute_weighted_index(&prices, &vec![&env, 0u32, 10_000]),
        Err(Ok(Error::WeightOutOfRange))
    );
    // Above the maximum.
    assert_eq!(
        client.try_compute_weighted_index(&vec![&env, 100i128], &vec![&env, MAX_WEIGHT_BPS + 1]),
        Err(Ok(Error::WeightOutOfRange))
    );
    // Minimum weight (1 bps) is accepted.
    assert_eq!(
        client.compute_weighted_index(&prices, &vec![&env, MIN_WEIGHT_BPS, 9_999]),
        200 // (100·1 + 200·9_999 + 5_000) / 10_000 = 199.99 → 200
    );
    // Maximum weight (10_000 bps) on a single component is the identity.
    assert_eq!(
        client.compute_weighted_index(&vec![&env, 12_345i128], &vec![&env, MAX_WEIGHT_BPS]),
        12_345
    );
}

#[test]
fn weighted_weights_must_sum_to_exactly_the_scale() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    let prices = vec![&env, 100i128, 200];
    assert_eq!(
        client.try_compute_weighted_index(&prices, &vec![&env, 5_000u32, 4_999]),
        Err(Ok(Error::WeightSumMismatch))
    );
    assert_eq!(
        client.try_compute_weighted_index(&prices, &vec![&env, 5_000u32, 5_001]),
        Err(Ok(Error::WeightSumMismatch))
    );
    assert_eq!(
        client.compute_weighted_index(&prices, &vec![&env, 5_000u32, 5_000]),
        150
    );
}

#[test]
fn weighted_component_prices_use_the_value_range() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    let w = vec![&env, 5_000u32, 5_000];
    assert_eq!(
        client.try_compute_weighted_index(&vec![&env, 0i128, 100], &w),
        Err(Ok(Error::NonPositiveValue))
    );
    assert_eq!(
        client.try_compute_weighted_index(&vec![&env, 100i128, KVI_MAX + 1], &w),
        Err(Ok(Error::IndexValueTooHigh))
    );
    // Both ends of the range are accepted and preserved.
    assert_eq!(client.compute_weighted_index(&vec![&env, 1i128, 1], &w), 1);
    assert_eq!(
        client.compute_weighted_index(&vec![&env, KVI_MAX, KVI_MAX], &w),
        KVI_MAX
    );
}

// ── CT-31 weighted aggregation: rounding rule (round half up) ────────────────

#[test]
fn weighted_rounds_exact_half_up() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    // 1.5 → 2
    assert_eq!(
        client.compute_weighted_index(&vec![&env, 1i128, 2], &vec![&env, 5_000u32, 5_000]),
        2
    );
    // 10.5 → 11
    assert_eq!(
        client.compute_weighted_index(&vec![&env, 10i128, 11], &vec![&env, 5_000u32, 5_000]),
        11
    );
}

#[test]
fn weighted_rounds_below_half_down_and_above_half_up() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    let p = vec![&env, 1i128, 2];
    // 1.4999 → 1 (just below half)
    assert_eq!(
        client.compute_weighted_index(&p, &vec![&env, 5_001u32, 4_999]),
        1
    );
    // 1.5001 → 2 (just above half)
    assert_eq!(
        client.compute_weighted_index(&p, &vec![&env, 4_999u32, 5_001]),
        2
    );
    // 10.25 → 10, 10.75 → 11
    let q = vec![&env, 10i128, 11];
    assert_eq!(
        client.compute_weighted_index(&q, &vec![&env, 7_500u32, 2_500]),
        10
    );
    assert_eq!(
        client.compute_weighted_index(&q, &vec![&env, 2_500u32, 7_500]),
        11
    );
}

#[test]
fn weighted_rounding_never_leaves_the_value_range() {
    let env = Env::default();
    let (client, _) = deploy(&env);
    // KVI_MAX − 0.5 rounds up to exactly KVI_MAX, never above.
    assert_eq!(
        client.compute_weighted_index(
            &vec![&env, KVI_MAX - 1, KVI_MAX],
            &vec![&env, 5_000u32, 5_000]
        ),
        KVI_MAX
    );
    // The smallest weighted result is never rounded down to zero.
    assert_eq!(
        client.compute_weighted_index(&vec![&env, 1i128, 2], &vec![&env, 9_999u32, 1]),
        1
    );
}

#[test]
fn weighted_publication_stores_the_rounded_value() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let country = Symbol::new(&env, "NG");

    let published = client.set_daily_index_weighted(
        &updater,
        &country,
        &1,
        &vec![&env, 10i128, 11],
        &vec![&env, 5_000u32, 5_000],
    );
    assert_eq!(published, 11);
    assert_eq!(client.get_daily_index(&country, &1), Some(11));
    assert_eq!(client.get_revision_count(&country, &1), 1);

    // Invalid weights publish nothing; the write-once rule still applies.
    assert_eq!(
        client.try_set_daily_index_weighted(
            &updater,
            &country,
            &2,
            &vec![&env, 10i128, 11],
            &vec![&env, 5_000u32, 4_000]
        ),
        Err(Ok(Error::WeightSumMismatch))
    );
    assert_eq!(client.get_daily_index(&country, &2), None);
    assert_eq!(
        client.try_set_daily_index_weighted(
            &updater,
            &country,
            &1,
            &vec![&env, 20i128],
            &vec![&env, 10_000u32]
        ),
        Err(Ok(Error::DuplicateWrite))
    );
    assert_eq!(client.get_daily_index(&country, &1), Some(11));
}

// ── CT-32 confidence metadata: immutable across publication and revisions ────

#[test]
fn metadata_bounds() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    let ng = Symbol::new(&env, "NG");

    assert_eq!(
        client.try_set_daily_index_with_metadata(
            &updater,
            &ng,
            &1,
            &100,
            &(MAX_CONFIDENCE_BPS + 1),
            &3
        ),
        Err(Ok(Error::InvalidConfidence))
    );
    assert_eq!(
        client.try_set_daily_index_with_metadata(&updater, &ng, &1, &100, &5_000, &0),
        Err(Ok(Error::InvalidSourceCount))
    );
    assert_eq!(client.get_daily_index(&ng, &1), None);
    assert_eq!(client.get_daily_metadata(&ng, &1), None);

    // Both ends of the confidence range are accepted.
    client.set_daily_index_with_metadata(&updater, &ng, &1, &100, &0, &1);
    client.set_daily_index_with_metadata(&updater, &ng, &2, &100, &MAX_CONFIDENCE_BPS, &1);
    assert_eq!(
        client.get_daily_metadata(&ng, &1).unwrap().confidence_bps,
        0
    );
    assert_eq!(
        client.get_daily_metadata(&ng, &2).unwrap().confidence_bps,
        MAX_CONFIDENCE_BPS
    );
}

#[test]
fn metadata_is_captured_with_the_initial_publication() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    env.ledger().with_mut(|l| {
        l.sequence_number = 10;
        l.timestamp = 5_000;
    });
    let ng = Symbol::new(&env, "NG");

    client.set_daily_index_with_metadata(&updater, &ng, &1, &1_000, &8_500, &4);
    assert_eq!(
        client.get_daily_metadata(&ng, &1),
        Some(IndexMetadata {
            confidence_bps: 8_500,
            source_count: 4,
            publisher: updater.clone(),
            ledger: 10,
            timestamp: 5_000,
        })
    );
    // Values published without metadata carry none.
    client.set_daily_index(&updater, &ng, &2, &1_000);
    assert_eq!(client.get_daily_metadata(&ng, &2), None);
}

#[test]
fn metadata_and_earlier_revisions_survive_republication_and_corrections() {
    let env = Env::default();
    let (client, updater) = deploy(&env);
    env.mock_all_auths();
    env.ledger().with_mut(|l| {
        l.sequence_number = 10;
        l.timestamp = 5_000;
    });
    let ng = Symbol::new(&env, "NG");
    let (admin, authority) = (Address::generate(&env), Address::generate(&env));
    client.set_admin(&admin);
    client.set_correction_authority(&authority);

    client.set_daily_index_with_metadata(&updater, &ng, &1, &1_000, &8_500, &4);
    let metadata = client.get_daily_metadata(&ng, &1).unwrap();
    let initial = client.get_revision(&ng, &1, &0).unwrap();

    // Later ledgers, a refused republication with different metadata...
    env.ledger().with_mut(|l| {
        l.sequence_number = 20;
        l.timestamp = 9_000;
    });
    assert_eq!(
        client.try_set_daily_index_with_metadata(&updater, &ng, &1, &2_000, &1_000, &1),
        Err(Ok(Error::DuplicateWrite))
    );
    // ...and both correction paths.
    client.correct_daily_index(&authority, &ng, &1, &1_100, &String::from_str(&env, "fix"));
    env.ledger().with_mut(|l| {
        l.sequence_number = 30;
        l.timestamp = 12_000;
    });
    client.admin_correct_daily_index(&admin, &ng, &1, &1_200);

    // The value moved, the metadata did not.
    assert_eq!(client.get_daily_index(&ng, &1), Some(1_200));
    assert_eq!(client.get_daily_metadata(&ng, &1), Some(metadata));

    // The initial revision is byte-for-byte unchanged; each correction is a
    // new entry carrying its own ledger/timestamp.
    assert_eq!(client.get_revision_count(&ng, &1), 3);
    assert_eq!(client.get_revision(&ng, &1, &0), Some(initial));
    let r1 = client.get_revision(&ng, &1, &1).unwrap();
    assert_eq!(
        (r1.ledger, r1.timestamp, r1.old_value, r1.value),
        (20, 9_000, 1_000, 1_100)
    );
    let r2 = client.get_revision(&ng, &1, &2).unwrap();
    assert_eq!(
        (r2.ledger, r2.timestamp, r2.old_value, r2.value),
        (30, 12_000, 1_100, 1_200)
    );
}
