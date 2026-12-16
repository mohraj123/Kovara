//! # CT-39 — Event schema compatibility tests.
//!
//! These tests pin down the on-the-wire schema (topic versus body
//! classification, field order, and field types) of every `PriceVault`
//! event by comparing the XDR the contract emits against an explicitly
//! constructed expected value.
//!
//! If a contract event is changed — a field added, removed, renamed,
//! retyped, or moved between topic and body — the XDR encoding changes and
//! one of these tests fails. The change then requires an explicit decoder
//! update before the test expectations can be adjusted, which is exactly
//! the safety gate this issue asks for.

#![cfg(test)]

use kovara_price_vault::{
    AuthorizationRevoked, CategoryAllowlistRemoved, CategoryPolicyUpdated,
    CountryAllowlistRemoved, MetadataCorrected, PriceSubmitted,
    PriceVault, PriceVaultClient, StatusChanged, SubmissionStatus,
    SubmitterPolicyUpdated, ValidityWindowPolicyUpdated, DEFAULT_VALIDITY_WINDOW_SECS,
    SCHEMA_VERSION,
};
use kovara_price_vault::status_reason;
use soroban_sdk::{
    testutils::{Address as _, Events as _},
    Address, Env, Symbol, Vec,
};

const TS: u64 = 1_000;

fn sym(env: &Env, s: &str) -> Symbol {
    Symbol::new(env, s)
}

#[test]
fn price_submitted_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let submitter = Address::generate(&env);
    let country = sym(&env, "KE");
    let category = sym(&env, "Rent");

    client
        .submit(
            &submitter,
            &country,
            &category,
            &750_i128,
            &TS,
            &DEFAULT_VALIDITY_WINDOW_SECS,
        )
        .unwrap();

    let expected = PriceSubmitted {
        country_iso: country,
        category,
        submitter: submitter.clone(),
        value: 750,
        valid_from: TS,
        valid_until: TS + DEFAULT_VALIDITY_WINDOW_SECS,
        status: SubmissionStatus::Pending,
        schema_version: SCHEMA_VERSION,
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn status_changed_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let submitter = Address::generate(&env);
    let verifier = Address::generate(&env);
    let country = sym(&env, "KE");
    let category = sym(&env, "Rent");

    client
        .submit(
            &submitter,
            &country,
            &category,
            &750_i128,
            &TS,
            &DEFAULT_VALIDITY_WINDOW_SECS,
        )
        .unwrap();

    client
        .set_status(
            &verifier,
            &country,
            &category,
            &TS,
            &SubmissionStatus::Verified,
        )
        .unwrap();

    let expected = StatusChanged {
        country_iso: country,
        category,
        timestamp: TS,
        actor: verifier,
        prior_status: SubmissionStatus::Pending,
        new_status: SubmissionStatus::Verified,
        reason: status_reason::UNSPECIFIED,
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn metadata_corrected_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);
    let submitter = Address::generate(&env);
    let country = sym(&env, "NG");
    let category = sym(&env, "Food");

    client.initialize(&admin).unwrap();
    client
        .submit(
            &submitter,
            &country,
            &category,
            &500_i128,
            &TS,
            &DEFAULT_VALIDITY_WINDOW_SECS,
        )
        .unwrap();

    let new_window = 3_600_u64;
    client
        .correct_metadata(&admin, &country, &category, &TS, &new_window)
        .unwrap();

    let expected = MetadataCorrected {
        country_iso: country,
        category,
        timestamp: TS,
        actor: admin,
        prior_valid_until: TS + DEFAULT_VALIDITY_WINDOW_SECS,
        new_valid_until: TS + new_window,
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn authorization_revoked_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);
    let alice = Address::generate(&env);
    let bob = Address::generate(&env);

    client.initialize(&admin).unwrap();
    client
        .set_authorizations(
            &admin,
            &vec![
                &env,
                Authorization {
                    submitter: alice.clone(),
                    categories: vec![&env, sym(&env, "Food"), sym(&env, "Rent")],
                },
                Authorization {
                    submitter: bob.clone(),
                    categories: Vec::new(&env),
                },
            ],
        )
        .unwrap();

    client.revoke_authorization(&admin, &alice).unwrap();

    let expected = AuthorizationRevoked {
        submitter: alice,
        admin: admin.clone(),
        categories: vec![&env, sym(&env, "Food"), sym(&env, "Rent")],
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn country_allowlist_removed_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);

    client.initialize(&admin).unwrap();
    let us = sym(&env, "US");
    let ng = sym(&env, "NG");
    client
        .set_country_allowlist(&admin, &Vec::from_array(&env, [us.clone(), ng.clone()]))
        .unwrap();
    client.set_country_allowlist(&admin, &Vec::from_array(&env, [us])).unwrap();

    let expected = CountryAllowlistRemoved {
        country_iso: ng,
        admin: admin.clone(),
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn category_allowlist_removed_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);

    client.initialize(&admin).unwrap();
    let food = sym(&env, "Food");
    let health = sym(&env, "Health");
    client
        .set_category_allowlist(&admin, &Vec::from_array(&env, [food.clone(), health.clone()]))
        .unwrap();
    client.set_category_allowlist(&admin, &Vec::from_array(&env, [food])).unwrap();

    let expected = CategoryAllowlistRemoved {
        category: health,
        admin: admin.clone(),
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn validity_window_policy_updated_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);

    client.initialize(&admin).unwrap();
    client.set_max_validity_window(&admin, &Some(7_200)).unwrap();

    let expected = ValidityWindowPolicyUpdated {
        actor: admin,
        max_validity_window_secs: Some(7_200),
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn category_policy_updated_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);
    let category = sym(&env, "Food");

    client.initialize(&admin).unwrap();
    client.set_category_enabled(&admin, &category, &false).unwrap();

    let expected = CategoryPolicyUpdated {
        actor: admin,
        category,
        enabled: false,
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}

#[test]
fn submitter_policy_updated_schema_is_pinned() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(PriceVault, ());
    let client = PriceVaultClient::new(&env, &id);
    let admin = Address::generate(&env);
    let submitter = Address::generate(&env);

    client.initialize(&admin).unwrap();
    client.set_submitter_allowed(&admin, &submitter, &false).unwrap();

    let expected = SubmitterPolicyUpdated {
        actor: admin,
        submitter,
        allowed: false,
    };
    assert_eq!(env.events().all(), [expected.to_xdr(&env, &id)]);
}
