//! CT-10 / CT-22 - paginated reward history and archived totals page.

use kovara_flow_rewards::{
    Error, FlowRewards, FlowRewardsClient, MAX_HISTORY_PAGE_SIZE, ROLE_SUBMITTER,
};
use soroban_sdk::{testutils::Address as _, Address, Env};

fn setup() -> (Env, FlowRewardsClient<'static>, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(FlowRewards, ());
    let client = FlowRewardsClient::new(&env, &id);
    let admin = Address::generate(&env);
    let recipient = Address::generate(&env);
    let asset = Address::generate(&env);
    client.fund_treasury(&admin, &asset, &100_000);
    (env, client, admin, recipient, asset)
}

#[test]
fn empty_history_before_any_grant() {
    let (_env, client, _admin, recipient, _asset) = setup();
    let page = client.reward_history(&recipient, &0, &10);
    assert_eq!(page.len(), 0);
    assert_eq!(client.grant_count(&recipient), 0);
}

#[test]
fn reward_history_pages_are_bounded_and_stable() {
    let (_env, client, admin, recipient, asset) = setup();
    for id in 1u64..=5 {
        client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &(id as i128 * 10), &id);
    }

    let first = client.reward_history(&recipient, &0, &2);
    let second = client.reward_history(&recipient, &2, &2);
    let last = client.reward_history(&recipient, &4, &2);
    assert_eq!(first.len(), 2);
    assert_eq!(second.len(), 2);
    assert_eq!(last.len(), 1);
    assert_eq!(first.get(0).unwrap().amount, 10);
    assert_eq!(second.get(0).unwrap().amount, 30);
    assert_eq!(last.get(0).unwrap().amount, 50);
}

#[test]
fn reward_history_rejects_invalid_page_size() {
    let (_env, client, _admin, recipient, _asset) = setup();
    assert_eq!(client.try_reward_history(&recipient, &0, &0), Err(Ok(Error::InvalidPageSize)));
    assert_eq!(
        client.try_reward_history(&recipient, &0, &(MAX_HISTORY_PAGE_SIZE + 1)),
        Err(Ok(Error::InvalidPageSize))
    );
}

#[test]
fn archived_totals_page_is_bounded() {
    let (_env, client, admin, _recipient, _asset) = setup();
    let asset = _asset;
    for i in 0..3u32 {
        let recipient = Address::generate(&client.env);
        client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &10, &(i as u64 + 1));
        client.claim(&recipient, &asset, &10);
    }
    client.archive_history(&10);

    let page = client.archived_totals_page(&0, &2).unwrap();
    assert_eq!(page.len(), 2);
    let page2 = client.archived_totals_page(&2, &2).unwrap();
    assert_eq!(page2.len(), 1);
    assert_eq!(client.archived_totals_page(&10, &2).unwrap().len(), 0);
    assert_eq!(client.try_archived_totals_page(&0, &0), Err(Ok(Error::InvalidPageSize)));
}
