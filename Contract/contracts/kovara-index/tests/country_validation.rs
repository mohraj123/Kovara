//! CT-041 — country identifier validation for `KovaraIndex`.
//!
//! The accepted set mirrors `PriceVault::registry::COUNTRY_CODES`. Unsupported
//! identifiers are rejected before authorization and before any storage access,
//! so a refused call leaves every stored key exactly as it was.

#![cfg(test)]

use kovara_index::{registry, Error, KovaraIndex, KovaraIndexClient};
use soroban_sdk::{testutils::Address as _, Address, Env, String, Symbol};

/// Codes that are deliberately absent from both registries. Lower-case and
/// longer forms catch case-sensitive or prefix-based checks.
const UNSUPPORTED: &[&str] = &["XX", "ZZ", "ng", "us", "USA", "FOOD"];

fn setup(env: &Env) -> (KovaraIndexClient<'_>, Address, Address, Address) {
    env.mock_all_auths();
    let contract_id = env.register(KovaraIndex, ());
    let client = KovaraIndexClient::new(env, &contract_id);
    let updater = Address::generate(env);
    let authority = Address::generate(env);
    let admin = Address::generate(env);
    client.set_correction_authority(&authority);
    client.set_admin(&admin);
    (client, updater, authority, admin)
}

/// An unsupported country must not leave any trace under its own keys.
fn assert_no_data(client: &KovaraIndexClient<'_>, country: &Symbol, date: u64) {
    assert_eq!(client.get_daily_index(country, &date), None);
    assert_eq!(client.get_daily_window(country, &date), None);
    assert_eq!(client.get_fresh_daily_index(country, &date, &1_500), None);
    assert_eq!(client.get_revision_count(country, &date), 0);
    assert_eq!(client.get_revision(country, &date, &0), None);
}

#[test]
fn registry_matches_price_vault() {
    let env = Env::default();
    let expected = [
        "US", "GB", "NG", "KE", "IN", "BR", "DE", "FR", "JP", "CN", "ZA", "GH", "EG", "TZ", "UG",
        "ET", "PH", "ID", "MX", "AR",
    ];
    assert_eq!(registry::COUNTRY_CODES, expected.as_slice());

    for code in expected {
        assert!(
            registry::is_supported_country(&env, &Symbol::new(&env, code)),
            "{code} must be supported"
        );
    }
    for code in UNSUPPORTED {
        assert!(
            !registry::is_supported_country(&env, &Symbol::new(&env, code)),
            "{code} must not be supported"
        );
    }
}

#[test]
fn every_supported_code_is_accepted_by_every_write_path() {
    let env = Env::default();
    let (client, updater, authority, admin) = setup(&env);
    let reason = String::from_str(&env, "ct-041");

    for (i, code) in registry::COUNTRY_CODES.iter().enumerate() {
        let country = Symbol::new(&env, code);
        let date = (i as u64) + 1;
        let windowed_date = date + 100;

        assert_eq!(
            client.try_set_daily_index(&updater, &country, &date, &1_000),
            Ok(Ok(())),
            "{code}: set_daily_index"
        );
        assert_eq!(
            client.try_set_daily_index_windowed(
                &updater,
                &country,
                &windowed_date,
                &1_100,
                &1_000,
                &2_000,
                &1_500,
            ),
            Ok(Ok(())),
            "{code}: set_daily_index_windowed"
        );
        assert_eq!(
            client.try_correct_daily_index(&authority, &country, &date, &1_200, &reason),
            Ok(Ok(())),
            "{code}: correct_daily_index"
        );
        assert_eq!(
            client.try_admin_correct_daily_index(&admin, &country, &windowed_date, &1_300),
            Ok(Ok(())),
            "{code}: admin_correct_daily_index"
        );

        assert_eq!(client.get_daily_index(&country, &date), Some(1_200));
        assert_eq!(
            client.get_daily_index(&country, &windowed_date),
            Some(1_300)
        );
    }
}

#[test]
fn every_unsupported_code_is_rejected_by_every_write_path() {
    let env = Env::default();
    let (client, updater, authority, admin) = setup(&env);
    let supported = Symbol::new(&env, "NG");
    let reason = String::from_str(&env, "attempted correction");

    // Seed one supported key per path so the assertions below also prove that
    // a rejected call cannot alter existing values, windows or revisions.
    client.set_daily_index(&updater, &supported, &1, &10_000);
    client.set_daily_index_windowed(&updater, &supported, &2, &11_000, &1_000, &2_000, &1_500);

    for code in UNSUPPORTED {
        let country = Symbol::new(&env, code);

        assert_eq!(
            client.try_set_daily_index(&updater, &country, &1, &12_000),
            Err(Ok(Error::InvalidCountry)),
            "{code}: set_daily_index"
        );
        assert_eq!(
            client.try_set_daily_index_windowed(
                &updater, &country, &2, &12_100, &1_000, &2_000, &1_500,
            ),
            Err(Ok(Error::InvalidCountry)),
            "{code}: set_daily_index_windowed"
        );
        assert_eq!(
            client.try_correct_daily_index(&authority, &country, &1, &12_200, &reason),
            Err(Ok(Error::InvalidCountry)),
            "{code}: correct_daily_index"
        );
        assert_eq!(
            client.try_admin_correct_daily_index(&admin, &country, &2, &12_300),
            Err(Ok(Error::InvalidCountry)),
            "{code}: admin_correct_daily_index"
        );

        // No key under the rejected country was created by any of the calls.
        assert_no_data(&client, &country, 1);
        assert_no_data(&client, &country, 2);
    }

    // The seeded records, their windows and their revision logs are untouched.
    assert_eq!(client.get_daily_index(&supported, &1), Some(10_000));
    assert_eq!(client.get_daily_index(&supported, &2), Some(11_000));
    assert_eq!(client.get_daily_window(&supported, &1), None);
    assert_eq!(
        client.get_daily_window(&supported, &2),
        Some((1_000, 2_000))
    );
    assert_eq!(client.get_revision_count(&supported, &1), 1);
    assert_eq!(client.get_revision_count(&supported, &2), 1);
    assert_eq!(client.get_correction_authority(), Some(authority));
    assert_eq!(client.get_admin(), Some(admin));
}

#[test]
fn unsupported_codes_are_invisible_on_every_read_path() {
    let env = Env::default();
    let (client, updater, _, _) = setup(&env);
    let supported = Symbol::new(&env, "NG");

    client.set_daily_index_windowed(&updater, &supported, &7, &10_000, &1_000, &2_000, &1_500);

    // The same date is readable for a supported country...
    assert_eq!(client.get_daily_index(&supported, &7), Some(10_000));
    assert_eq!(
        client.get_daily_window(&supported, &7),
        Some((1_000, 2_000))
    );
    assert_eq!(
        client.get_fresh_daily_index(&supported, &7, &1_500),
        Some(10_000)
    );
    assert_eq!(client.get_revision_count(&supported, &7), 1);
    assert!(client.get_revision(&supported, &7, &0).is_some());

    // ...and invisible for every unsupported country.
    for code in UNSUPPORTED {
        let country = Symbol::new(&env, code);
        assert_eq!(client.get_daily_index(&country, &7), None, "{code}");
        assert_eq!(client.get_daily_window(&country, &7), None, "{code}");
        assert_eq!(
            client.get_fresh_daily_index(&country, &7, &1_500),
            None,
            "{code}"
        );
        assert_eq!(client.get_revision_count(&country, &7), 0, "{code}");
        assert_eq!(client.get_revision(&country, &7, &0), None, "{code}");
    }

    // The supported record was not disturbed by the rejected reads.
    assert_eq!(client.get_daily_index(&supported, &7), Some(10_000));
}

#[test]
fn country_check_precedes_auth_and_other_validation() {
    let env = Env::default();
    let (client, updater, authority, admin) = setup(&env);
    let bad = Symbol::new(&env, "XX");
    let stranger = Address::generate(&env);
    client.set_updater(&admin, &updater);

    // A bad country wins over a wrong signer, a zero date, an invalid window,
    // an out-of-window timestamp, an unconfigured authority and a missing key.
    assert_eq!(
        client.try_set_daily_index(&stranger, &bad, &0, &0),
        Err(Ok(Error::InvalidCountry))
    );
    assert_eq!(
        client.try_set_daily_index_windowed(&stranger, &bad, &0, &0, &2_000, &1_000, &0),
        Err(Ok(Error::InvalidCountry))
    );
    assert_eq!(
        client.try_correct_daily_index(&stranger, &bad, &0, &0, &String::from_str(&env, "bad")),
        Err(Ok(Error::InvalidCountry))
    );
    assert_eq!(
        client.try_admin_correct_daily_index(&stranger, &bad, &0, &0),
        Err(Ok(Error::InvalidCountry))
    );

    // Configuration is unchanged and nothing was written by the refused calls.
    assert_eq!(client.get_updater(), Some(updater));
    assert_eq!(client.get_correction_authority(), Some(authority));
    assert_eq!(client.get_admin(), Some(admin));
    assert_no_data(&client, &bad, 0);
}
