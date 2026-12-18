//! CT-40 — cross-contract asset allowlist coordination.
//!
//! Configuration expectation (shared with `price-vault`):
//! * Empty allowlist ⇒ unrestricted.
//! * Non-empty allowlist ⇒ only listed assets pass `is_asset_allowed`.
//! Rejection: `Error::AssetNotAllowed` before any balance mutation.

use kovara_flow_rewards::{Error, FlowRewards, FlowRewardsClient};
use soroban_sdk::{testutils::Address as _, Address, Env, Vec};

fn setup(env: &Env) -> (FlowRewardsClient<'_>, Address) {
    env.mock_all_auths();
    let client = FlowRewardsClient::new(env, &env.register(FlowRewards, ()));
    let admin = Address::generate(env);
    // bootstrap admin if the contract exposes a one-shot setter
    let _ = client.try_set_admin(&admin);
    (client, admin)
}

#[test]
fn empty_allowlist_permits_any_asset() {
    let env = Env::default();
    let (client, _admin) = setup(&env);
    let asset = Address::generate(&env);
    assert!(client.is_asset_allowed(&asset));
    assert!(client.get_asset_allowlist().is_empty());
}

#[test]
fn non_empty_allowlist_rejects_unknown_assets() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let allowed = Address::generate(&env);
    let other = Address::generate(&env);
    let mut list = Vec::new(&env);
    list.push_back(allowed.clone());
    client.set_asset_allowlist(&admin, &list);

    assert!(client.is_asset_allowed(&allowed));
    assert!(!client.is_asset_allowed(&other));
    assert_eq!(
        client.try_require_asset_allowed(&other),
        Err(Ok(Error::AssetNotAllowed))
    );
}
