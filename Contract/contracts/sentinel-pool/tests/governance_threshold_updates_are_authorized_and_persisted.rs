use kovara_sentinel_pool::{Error, PendingThresholdUpdate, SentinelPool, SentinelPoolClient};
use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    Address, Env,
};

fn setup(env: &Env) -> (SentinelPoolClient<'_>, Address, Address) {
    env.mock_all_auths();
    let contract_id = env.register(SentinelPool, ());
    let client = SentinelPoolClient::new(env, &contract_id);
    let admin = Address::generate(env);
    let governance = Address::generate(env);
    client.initialize(&admin, &governance, &100, &10, &2);
    (client, admin, governance)
}

#[test]
fn scheduled_threshold_update_rejects_early_activation_and_persists_when_ready() {
    let env = Env::default();
    let (client, admin, _governance) = setup(&env);

    env.ledger().with_mut(|l| l.sequence_number = 10);
    client.schedule_threshold_update(&admin, &4, &20);

    assert_eq!(client.threshold(), 2);
    assert_eq!(
        client.pending_threshold_update(),
        Some(PendingThresholdUpdate {
            threshold: 4,
            activate_at: 20,
        })
    );

    // Early activation at the scheduling ledger is rejected.
    assert_eq!(
        client.try_activate_threshold_update(&admin),
        Err(Ok(Error::ThresholdActivationTooEarly))
    );
    assert_eq!(client.threshold(), 2);

    // Early activation one ledger before the activation boundary is still rejected.
    env.ledger().with_mut(|l| l.sequence_number = 19);
    assert_eq!(
        client.try_activate_threshold_update(&admin),
        Err(Ok(Error::ThresholdActivationTooEarly))
    );
    assert_eq!(client.threshold(), 2);
    assert!(client.pending_threshold_update().is_some());

    // Activation at the scheduled ledger succeeds and persists the new threshold.
    env.ledger().with_mut(|l| l.sequence_number = 20);
    client.activate_threshold_update(&admin);

    assert_eq!(client.threshold(), 4);
    assert_eq!(client.pending_threshold_update(), None);

    // Re-activating once cleared is rejected.
    assert_eq!(
        client.try_activate_threshold_update(&admin),
        Err(Ok(Error::ThresholdUpdateNotPending))
    );
}

#[test]
fn non_admin_cannot_schedule_or_activate_threshold_update() {
    let env = Env::default();
    let (client, admin, governance) = setup(&env);
    let attacker = Address::generate(&env);

    env.ledger().with_mut(|l| l.sequence_number = 10);

    assert_eq!(
        client.try_schedule_threshold_update(&attacker, &5, &20),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(
        client.try_schedule_threshold_update(&governance, &5, &20),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.pending_threshold_update(), None);
    assert_eq!(client.threshold(), 2);

    client.schedule_threshold_update(&admin, &5, &20);
    env.ledger().with_mut(|l| l.sequence_number = 20);

    assert_eq!(
        client.try_activate_threshold_update(&attacker),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(
        client.try_activate_threshold_update(&governance),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.threshold(), 2);
    assert!(client.pending_threshold_update().is_some());

    client.activate_threshold_update(&admin);
    assert_eq!(client.threshold(), 5);
    assert_eq!(client.pending_threshold_update(), None);
}

#[test]
fn governance_threshold_updates_are_authorized_and_persisted() {
    let env = Env::default();
    let (client, admin, governance) = setup(&env);
    let attacker = Address::generate(&env);

    assert_eq!(
        client.try_set_threshold(&attacker, &4),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(
        client.try_set_threshold(&governance, &4),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.threshold(), 2);

    assert_eq!(
        client.try_set_threshold(&admin, &0),
        Err(Ok(Error::InvalidThreshold))
    );
    assert_eq!(
        client.try_schedule_threshold_update(&admin, &0, &20),
        Err(Ok(Error::InvalidThreshold))
    );

    client.set_threshold(&admin, &4);
    assert_eq!(client.threshold(), 4);
}
