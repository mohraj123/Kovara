use kovara_flow_rewards::{
    DataKey, Error, FlowRewards, FlowRewardsClient, LegacyGrantRecord, ROLE_SUBMITTER,
    SCHEMA_VERSION,
};
use soroban_sdk::{testutils::Address as _, Address, Env};

fn setup() -> (Env, FlowRewardsClient<'static>, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(FlowRewards, ());
    let client = FlowRewardsClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let recipient = Address::generate(&env);
    let asset = Address::generate(&env);
    client.set_admin(&admin);
    client.fund_treasury(&admin, &asset, &100);
    (env, client, admin, recipient, asset)
}

#[test]
fn schema_version_is_public_and_migration_records_the_current_version() {
    let (_env, client, admin, recipient, asset) = setup();
    assert_eq!(client.schema_version(), None);
    assert_eq!(client.expected_schema_version(), SCHEMA_VERSION);

    client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &50, &1);
    client.migrate(&admin);

    assert_eq!(client.schema_version(), Some(SCHEMA_VERSION));
}

#[test]
fn migration_preserves_timestamped_records_from_the_unversioned_layout() {
    let (env, client, admin, recipient, asset) = setup();
    client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &50, &1);
    let timestamp = client.grant_timestamp(&1);

    env.as_contract(&client.address, || {
        env.storage().instance().remove(&DataKey::SchemaVersion);
    });
    client.migrate(&admin);

    assert_eq!(client.schema_version(), Some(SCHEMA_VERSION));
    assert_eq!(client.grant_timestamp(&1), timestamp);
    assert_eq!(client.total_granted(&recipient, &asset), 50);
}

#[test]
fn migration_upgrades_legacy_records_without_inventing_timestamps() {
    let (env, client, admin, recipient, asset) = setup();
    client.grant(&admin, &recipient, &asset, &ROLE_SUBMITTER, &50, &1);

    env.as_contract(&client.address, || {
        env.storage().persistent().set(
            &DataKey::GrantRecord(1),
            &LegacyGrantRecord {
                recipient: recipient.clone(),
                asset: asset.clone(),
                amount: 50,
                claimed: 0,
                revoked: 0,
            },
        );
        env.storage().instance().remove(&DataKey::SchemaVersion);
    });
    client.migrate(&admin);

    let history = client.reward_history(&recipient, &0, &1);
    let record = history.get(0).unwrap();
    assert_eq!(record.amount, 50);
    assert_eq!(record.granted_at, 0);
    assert_eq!(client.grant_timestamp(&1), None);
    assert_eq!(client.total_granted(&recipient, &asset), 50);
}

#[test]
fn migration_refuses_to_downgrade_a_newer_schema() {
    let (env, client, admin, _recipient, _asset) = setup();
    env.as_contract(&client.address, || {
        env.storage().instance().set(&DataKey::SchemaVersion, &99u32);
    });

    assert_eq!(
        client.try_migrate(&admin),
        Err(Ok(Error::UnsupportedSchemaVersion))
    );
    assert_eq!(client.schema_version(), Some(99));
}
