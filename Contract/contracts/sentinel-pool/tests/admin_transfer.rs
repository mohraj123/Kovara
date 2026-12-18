use kovara_sentinel_pool::{Error, SentinelPool, SentinelPoolClient};
use soroban_sdk::{testutils::{Address as _, Events as _}, Address, Env};

fn setup(env: &Env) -> (SentinelPoolClient<'_>, Address) {
    env.mock_all_auths();
    let client = SentinelPoolClient::new(env, &env.register(SentinelPool, ()));
    let admin = Address::generate(env);
    let governance = Address::generate(env);
    client.initialize(&admin, &governance, &100, &10, &2);
    (client, admin)
}

#[test]
fn proposal_does_not_change_admin_until_accepted() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let next = Address::generate(&env);

    client.propose_admin(&admin, &next);
    assert_eq!(client.pending_admin(), Some(next.clone()));

    client.accept_admin(&next);
    assert_eq!(client.pending_admin(), None);

    // The old admin can no longer act; the new one can.
    let other = Address::generate(&env);
    assert_eq!(client.try_propose_admin(&admin, &other), Err(Ok(Error::Unauthorized)));
    client.propose_admin(&next, &other);
}

#[test]
fn new_proposal_replaces_previous_one() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let first = Address::generate(&env);
    let second = Address::generate(&env);

    client.propose_admin(&admin, &first);
    client.propose_admin(&admin, &second);

    assert_eq!(client.try_accept_admin(&first), Err(Ok(Error::Unauthorized)));
    client.accept_admin(&second);
}

#[test]
fn unauthorized_acceptance_is_rejected() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let next = Address::generate(&env);
    let stranger = Address::generate(&env);

    assert_eq!(client.try_accept_admin(&next), Err(Ok(Error::Unauthorized)));

    client.propose_admin(&admin, &next);
    assert_eq!(client.try_accept_admin(&stranger), Err(Ok(Error::Unauthorized)));
    assert_eq!(client.pending_admin(), Some(next));
}


#[test]
fn transfer_admin_is_a_two_step_rotation_with_auditable_events() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let nominee = Address::generate(&env);
    let outsider = Address::generate(&env);

    let initial_events = env.events().all().events().len();
    // Only the stored admin can initiate. A rejected call emits no event.
    assert_eq!(
        client.try_transfer_admin(&outsider, &nominee),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.pending_admin(), None);
    assert_eq!(env.events().all().events().len(), initial_events);

    client.transfer_admin(&admin, &nominee);
    assert_eq!(env.events().all().events().len(), initial_events + 1);
    assert_eq!(client.pending_admin(), Some(nominee.clone()));

    // Merely being nominated grants no governance configuration rights.
    assert_eq!(
        client.try_set_threshold(&nominee, &3),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(env.events().all().events().len(), initial_events);
    assert_eq!(
        client.try_accept_admin(&outsider),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(env.events().all().events().len(), initial_events);

    client.accept_admin(&nominee);
    assert_eq!(env.events().all().events().len(), initial_events + 1);
    assert_eq!(client.pending_admin(), None);

    // The original admin's permissions are revoked immediately.
    assert_eq!(
        client.try_set_threshold(&admin, &3),
        Err(Ok(Error::Unauthorized))
    );
    client.set_threshold(&nominee, &3);
    assert_eq!(client.threshold(), 3);
    assert_eq!(
        client.try_accept_admin(&nominee),
        Err(Ok(Error::Unauthorized))
    );
}

#[test]
fn a_replaced_admin_nominee_cannot_accept_and_emits_no_completion_event() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let old_nominee = Address::generate(&env);
    let new_nominee = Address::generate(&env);

    let initial_events = env.events().all().events().len();
    // Keep the existing propose_admin entrypoint backward-compatible.
    client.propose_admin(&admin, &old_nominee);
    assert_eq!(env.events().all().events().len(), initial_events + 1);
    client.transfer_admin(&admin, &new_nominee);
    assert_eq!(env.events().all().events().len(), initial_events + 1);
    assert_eq!(client.pending_admin(), Some(new_nominee.clone()));

    assert_eq!(
        client.try_accept_admin(&old_nominee),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(env.events().all().events().len(), initial_events);

    client.accept_admin(&new_nominee);
    assert_eq!(env.events().all().events().len(), initial_events + 1);
    assert_eq!(client.pending_admin(), None);
}

#[test]
fn failed_acceptance_leaves_current_governance_unchanged() {
    let env = Env::default();
    env.mock_all_auths();
    let client = SentinelPoolClient::new(&env, &env.register(SentinelPool, ()));
    let admin = Address::generate(&env);
    let governance = Address::generate(&env);
    let nominee = Address::generate(&env);
    let replacement = Address::generate(&env);
    let stranger = Address::generate(&env);

    client.initialize(&admin, &governance, &100, &10, &2);
    assert_eq!(client.governance(), Some(governance.clone()));

    // Failed acceptance when no transfer is pending leaves governance and admin unchanged.
    assert_eq!(
        client.try_accept_admin(&stranger),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.governance(), Some(governance.clone()));
    assert_eq!(client.pending_admin(), None);

    // Failed acceptance by an unauthorized caller leaves governance, admin, and pending nominee unchanged.
    client.transfer_admin(&admin, &nominee);
    assert_eq!(
        client.try_accept_admin(&stranger),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.governance(), Some(governance.clone()));
    assert_eq!(client.pending_admin(), Some(nominee.clone()));

    // Failed acceptance by a replaced nominee leaves governance and current admin unchanged.
    client.transfer_admin(&admin, &replacement);
    assert_eq!(
        client.try_accept_admin(&nominee),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.governance(), Some(governance.clone()));
    assert_eq!(client.pending_admin(), Some(replacement));

    // Current admin still retains authority to update threshold and governance configuration.
    client.set_threshold(&admin, &3);
    assert_eq!(client.threshold(), 3);
    assert_eq!(client.governance(), Some(governance));
}

/// CT-42 authorization matrix: success path and no-state-change on denial.
#[test]
fn auth_matrix_success_and_denial_leave_state_consistent() {
    let env = Env::default();
    let (client, admin) = setup(&env);
    let nominee = Address::generate(&env);
    let outsider = Address::generate(&env);

    // Denial: outsider cannot propose — pending stays None, threshold unchanged.
    let threshold_before = client.threshold();
    assert_eq!(
        client.try_propose_admin(&outsider, &nominee),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.pending_admin(), None);
    assert_eq!(client.threshold(), threshold_before);

    // Success: admin proposes, nominee accepts.
    client.propose_admin(&admin, &nominee);
    assert_eq!(client.pending_admin(), Some(nominee.clone()));
    client.accept_admin(&nominee);
    assert_eq!(client.pending_admin(), None);

    // Denial after transfer: old admin cannot act; state (threshold) unchanged.
    assert_eq!(
        client.try_set_threshold(&admin, &(threshold_before + 1)),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(client.threshold(), threshold_before);
    client.set_threshold(&nominee, &(threshold_before + 1));
    assert_eq!(client.threshold(), threshold_before + 1);
}
