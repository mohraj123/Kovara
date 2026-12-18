//! CT-36 — correction reason length bounds and correction history.
//!
//! Accepted range for a correction reason, in UTF-8 bytes, both inclusive:
//! `CORRECTION_REASON_MIN_LEN..=CORRECTION_REASON_MAX_LEN` (`1..=256`).
//! Corrected values use the same `KVI_MIN..=KVI_MAX` range as a publication.
//! A refused correction leaves the value and the revision log unchanged.

use kovara_index::{
    Error, KovaraIndex, KovaraIndexClient, CORRECTION_REASON_MAX_LEN, CORRECTION_REASON_MIN_LEN,
    KVI_MAX, KVI_MIN, MAX_DATE_RANGE_SPAN};
use soroban_sdk::{testutils::Address as _, Address, Env, String, Symbol};

struct Setup<'a> {
    env: Env,
    client: KovaraIndexClient<'a>,
    authority: Address,
    country: Symbol,
}

/// A contract with a correction authority and one published value (NG, day 1 = 1000).
fn setup<'a>() -> Setup<'a> {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(KovaraIndex, ());
    let client = KovaraIndexClient::new(&env, &id);
    let authority = Address::generate(&env);
    let updater = Address::generate(&env);
    let country = Symbol::new(&env, "NG");
    client.set_correction_authority(&authority);
    client.set_daily_index(&updater, &country, &1, &1_000);
    Setup {
        env,
        client,
        authority,
        country,
    }
}

/// A reason of exactly `len` ASCII bytes.
fn reason_of_len(env: &Env, len: u32) -> String {
    let bytes = [b'r'; 512];
    String::from_bytes(env, &bytes[..len as usize])
}

#[test]
fn documented_reason_range_is_one_to_256_bytes() {
    assert_eq!(CORRECTION_REASON_MIN_LEN, 1);
    assert_eq!(CORRECTION_REASON_MAX_LEN, 256);
}

#[test]
fn empty_reason_is_rejected() {
    let s = setup();
    assert_eq!(
        s.client.try_correct_daily_index(
            &s.authority,
            &s.country,
            &1,
            &1_100,
            &reason_of_len(&s.env, CORRECTION_REASON_MIN_LEN - 1)
        ),
        Err(Ok(Error::ReasonTooShort))
    );
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_000));
    assert_eq!(s.client.get_revision_count(&s.country, &1), 1);
}

#[test]
fn minimum_length_reason_is_accepted() {
    let s = setup();
    let reason = reason_of_len(&s.env, CORRECTION_REASON_MIN_LEN);
    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &1_100, &reason);
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_100));
    assert_eq!(
        s.client.get_revision(&s.country, &1, &1).unwrap().reason,
        reason
    );
}

#[test]
fn maximum_length_reason_is_accepted() {
    let s = setup();
    let reason = reason_of_len(&s.env, CORRECTION_REASON_MAX_LEN);
    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &1_100, &reason);
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_100));
    assert_eq!(
        s.client.get_revision(&s.country, &1, &1).unwrap().reason,
        reason
    );
}

#[test]
fn reason_one_byte_over_maximum_is_rejected() {
    let s = setup();
    assert_eq!(
        s.client.try_correct_daily_index(
            &s.authority,
            &s.country,
            &1,
            &1_100,
            &reason_of_len(&s.env, CORRECTION_REASON_MAX_LEN + 1)
        ),
        Err(Ok(Error::ReasonTooLong))
    );
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_000));
    assert_eq!(s.client.get_revision_count(&s.country, &1), 1);
}

#[test]
fn reason_length_is_measured_in_bytes_not_characters() {
    let s = setup();
    // "é" is two UTF-8 bytes: 128 of them is exactly 256 bytes (accepted)...
    let at_max = "é".repeat(128);
    s.client.correct_daily_index(
        &s.authority,
        &s.country,
        &1,
        &1_100,
        &String::from_str(&s.env, &at_max),
    );
    // ...and 129 of them is 258 bytes, though only 129 characters (refused).
    let over = "é".repeat(129);
    assert_eq!(
        s.client.try_correct_daily_index(
            &s.authority,
            &s.country,
            &1,
            &1_200,
            &String::from_str(&s.env, &over)
        ),
        Err(Ok(Error::ReasonTooLong))
    );
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_100));
}

#[test]
fn corrected_value_uses_the_publication_range() {
    let s = setup();
    let reason = String::from_str(&s.env, "range check");
    assert_eq!(
        s.client
            .try_correct_daily_index(&s.authority, &s.country, &1, &(KVI_MIN - 1), &reason),
        Err(Ok(Error::NonPositiveValue))
    );
    assert_eq!(
        s.client
            .try_correct_daily_index(&s.authority, &s.country, &1, &(KVI_MAX + 1), &reason),
        Err(Ok(Error::IndexValueTooHigh))
    );
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_000));

    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &KVI_MIN, &reason);
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(KVI_MIN));
    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &KVI_MAX, &reason);
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(KVI_MAX));
}

#[test]
fn history_is_append_only_and_records_old_new_and_reason() {
    let s = setup();
    let first = String::from_str(&s.env, "oracle feed error");
    let second = String::from_str(&s.env, "late source reconciliation");
    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &1_100, &first);
    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &1_150, &second);

    assert_eq!(s.client.get_revision_count(&s.country, &1), 3);
    let r1 = s.client.get_revision(&s.country, &1, &1).unwrap();
    assert_eq!(
        (r1.old_value, r1.value, r1.correction),
        (1_000, 1_100, true)
    );
    assert_eq!(r1.reason, first);
    let r2 = s.client.get_revision(&s.country, &1, &2).unwrap();
    assert_eq!(
        (r2.old_value, r2.value, r2.correction),
        (1_100, 1_150, true)
    );
    assert_eq!(r2.reason, second);
    assert_eq!(s.client.get_revision(&s.country, &1, &3), None);
}

#[test]
fn rejected_correction_leaves_history_and_value_unchanged() {
    let s = setup();
    let outsider = Address::generate(&s.env);
    assert_eq!(
        s.client.try_correct_daily_index(
            &outsider,
            &s.country,
            &1,
            &999,
            &String::from_str(&s.env, "bad")
        ),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(s.client.get_daily_index(&s.country, &1), Some(1_000));
    assert_eq!(s.client.get_revision_count(&s.country, &1), 1);
}

#[test]
fn revision_pages_are_stable_as_history_grows() {
    let s = setup();
    let reason = reason_of_len(&s.env, 4);
    for value in [1_100, 1_200, 1_300] {
        s.client
            .correct_daily_index(&s.authority, &s.country, &1, &value, &reason);
    }

    let first = s.client.get_revision_page(&s.country, &1, &0, &2);
    assert_eq!(first.total, 4);
    assert_eq!(first.revisions.len(), 2);
    assert_eq!(first.next_cursor, Some(2));

    s.client
        .correct_daily_index(&s.authority, &s.country, &1, &1_400, &reason);
    assert_eq!(
        s.client.get_revision_page(&s.country, &1, &0, &2).revisions,
        first.revisions
    );

    let rest = s.client.get_revision_page(&s.country, &1, &2, &100);
    assert_eq!(rest.revisions.len(), 3);
    assert_eq!(rest.next_cursor, None);
    assert!(s
        .client
        .get_revision_page(&s.country, &1, &5, &2)
        .revisions
        .is_empty());
}

// ── CT-33: bounded date-range index query ──────────────────────────────────

#[test]
fn date_range_query_returns_values_and_zeros_for_missing_dates() {
    let s = setup();
    // setup already published date 1 = 1000; publish another day with a fresh updater addr
    let updater = Address::generate(&s.env);
    s.client.set_daily_index(&updater, &s.country, &3, &3_000);

    let page = s.client.get_daily_index_range(&s.country, &1, &3);
    assert_eq!(page.len(), 3);
    assert_eq!(page.get(0).unwrap(), 1_000);
    assert_eq!(page.get(1).unwrap(), 0); // missing date → deterministic 0
    assert_eq!(page.get(2).unwrap(), 3_000);
}

#[test]
fn date_range_rejects_inverted_and_oversized_spans() {
    let s = setup();
    assert_eq!(
        s.client.try_get_daily_index_range(&s.country, &5, &1),
        Err(Ok(Error::InvalidDateRange))
    );
    assert_eq!(
        s.client.try_get_daily_index_range(&s.country, &1, &(1 + MAX_DATE_RANGE_SPAN)),
        Err(Ok(Error::InvalidDateRange))
    );
    assert_eq!(
        s.client.try_get_daily_index_range(&s.country, &0, &1),
        Err(Ok(Error::InvalidDate))
    );
}

#[test]
fn date_range_unsupported_country_is_empty() {
    let s = setup();
    let bad = Symbol::new(&s.env, "ZZ");
    let page = s.client.get_daily_index_range(&bad, &1, &3);
    assert_eq!(page.len(), 0);
}
