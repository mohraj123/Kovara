use kovara_flow_rewards::{Error, FlowRewards, FlowRewardsClient, ROLE_SUBMITTER};
use soroban_sdk::{testutils::{Address as _, Ledger as _}, Address, Env};

#[test]
fn expired_grant_can_be_reclaimed_once() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(FlowRewards, ());
    let client = FlowRewardsClient::new(&env, &id);
    let admin = Address::generate(&env);
    let recipient = Address::generate(&env);
    let asset = Address::generate(&env);

    client.fund_treasury(&admin, &asset, &100);
    client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &50, &1);
    client.set_grant_expiry(&admin, &1, &100);
    env.ledger().with_mut(|l| l.timestamp = 100);

    let reclaimed = client.expire_grant(&1);
    assert_eq!(reclaimed, 50);
    assert_eq!(client.claimable(&recipient, &asset), 0);
    assert_eq!(client.treasury_balance(&asset), 100);
    assert_eq!(client.try_expire_grant(&1), Err(Ok(Error::GrantAlreadyRevoked)));
}

#[test]
fn cannot_claim_after_expiry() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(FlowRewards, ());
    let client = FlowRewardsClient::new(&env, &id);
    let admin = Address::generate(&env);
    let recipient = Address::generate(&env);
    let asset = Address::generate(&env);

    client.fund_treasury(&admin, &asset, &100);
    client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &50, &1);
    client.set_grant_expiry(&admin, &1, &10);
    env.ledger().with_mut(|l| l.timestamp = 10);

    assert_eq!(client.try_claim(&recipient, &asset, &10), Err(Ok(Error::InsufficientClaimable)));
}
