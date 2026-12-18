//! Updater authorization, delayed rotation (CT-35), revision history and
//! admin correction.
//!
//! The active updater remains in control until a *valid* acceptance: a
//! pending nomination, accepted by exactly the nominee, at or after
//! `effective_at = nominated_at + UPDATER_ROTATION_DELAY`.

use kovara_index::{Error, KovaraIndex, KovaraIndexClient, PendingUpdater, UPDATER_ROTATION_DELAY, CORRECTION_AUTHORITY_ROTATION_DELAY, PendingCorrectionAuthority};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    Address, Env, Symbol,
};

const T0: u64 = 1_000_000;

struct Setup<'a> {
    env: Env,
    client: KovaraIndexClient<'a>,
    admin: Address,
    u1: Address,
    u2: Address,
    ng: Symbol,
}

/// Admin configured, `u1` the active updater, ledger time at `T0`.
fn setup<'a>() -> Setup<'a> {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = T0);
    let id = env.register(KovaraIndex, ());
    let client = KovaraIndexClient::new(&env, &id);
    let (admin, u1, u2) = (
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
    );
    client.set_admin(&admin);
    client.set_updater(&admin, &u1);
    let ng = Symbol::new(&env, "NG");
    Setup {
        env,
        client,
        admin,
        u1,
        u2,
        ng,
    }
}

fn set_time(env: &Env, ts: u64) {
    env.ledger().with_mut(|l| l.timestamp = ts);
}

#[test]
fn admin_and_initial_updater_configuration() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register(KovaraIndex, ());
    let client = KovaraIndexClient::new(&env, &id);
    let (admin, u1, u2) = (
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
    );
    let ng = Symbol::new(&env, "NG");

    // Updater management needs an admin first; the admin role is one-shot.
    assert_eq!(
        client.try_set_updater(&admin, &u1),
        Err(Ok(Error::AdminNotConfigured))
    );
    client.set_admin(&admin);
    assert_eq!(
        client.try_set_admin(&u1),
        Err(Ok(Error::AdminAlreadyConfigured))
    );
    assert_eq!(
        client.try_set_updater(&u1, &u1),
        Err(Ok(Error::Unauthorized))
    );
    // Rotation needs an active updater to rotate from.
    assert_eq!(
        client.try_rotate_updater(&admin, &u2),
        Err(Ok(Error::UpdaterNotConfigured))
    );

    // Only the configured updater may publish.
    client.set_updater(&admin, &u1);
    assert_eq!(client.get_updater(), Some(u1.clone()));
    assert_eq!(
        client.try_set_daily_index(&u2, &ng, &1, &100),
        Err(Ok(Error::Unauthorized))
    );
    client.set_daily_index(&u1, &ng, &1, &100);

    // set_updater cannot be used to skip the delayed rotation.
    assert_eq!(
        client.try_set_updater(&admin, &u2),
        Err(Ok(Error::UpdaterAlreadyConfigured))
    );
    assert_eq!(client.get_updater(), Some(u1));
}

#[test]
fn active_updater_keeps_control_while_rotation_is_pending() {
    let s = setup();
    s.client.rotate_updater(&s.admin, &s.u2);

    assert_eq!(
        s.client.get_pending_updater(),
        Some(PendingUpdater {
            updater: s.u2.clone(),
            effective_at: T0 + UPDATER_ROTATION_DELAY,
        })
    );
    // Nomination alone hands nothing over.
    assert_eq!(s.client.get_updater(), Some(s.u1.clone()));
    s.client.set_daily_index(&s.u1, &s.ng, &1, &100);
    assert_eq!(
        s.client.try_set_daily_index(&s.u2, &s.ng, &2, &200),
        Err(Ok(Error::Unauthorized))
    );
}

#[test]
fn acceptance_one_second_before_the_delay_is_refused() {
    let s = setup();
    s.client.rotate_updater(&s.admin, &s.u2);

    set_time(&s.env, T0 + UPDATER_ROTATION_DELAY - 1);
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.u2),
        Err(Ok(Error::RotationDelayNotElapsed))
    );
    // The refusal changed nothing: u1 still publishes, nomination intact.
    assert_eq!(s.client.get_updater(), Some(s.u1.clone()));
    assert!(s.client.get_pending_updater().is_some());
    s.client.set_daily_index(&s.u1, &s.ng, &1, &100);
}

#[test]
fn acceptance_exactly_at_effective_time_hands_over_control() {
    let s = setup();
    s.client.rotate_updater(&s.admin, &s.u2);

    set_time(&s.env, T0 + UPDATER_ROTATION_DELAY);
    s.client.accept_updater_rotation(&s.u2);

    assert_eq!(s.client.get_updater(), Some(s.u2.clone()));
    assert_eq!(s.client.get_pending_updater(), None);
    // The old updater loses access, the new one gains it.
    assert_eq!(
        s.client.try_set_daily_index(&s.u1, &s.ng, &1, &100),
        Err(Ok(Error::Unauthorized))
    );
    s.client.set_daily_index(&s.u2, &s.ng, &1, &100);
    // The nomination is consumed: it cannot be accepted twice.
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.u2),
        Err(Ok(Error::NoPendingRotation))
    );
}

#[test]
fn only_the_nominee_can_accept() {
    let s = setup();
    s.client.rotate_updater(&s.admin, &s.u2);
    set_time(&s.env, T0 + UPDATER_ROTATION_DELAY);

    let intruder = Address::generate(&s.env);
    assert_eq!(
        s.client.try_accept_updater_rotation(&intruder),
        Err(Ok(Error::Unauthorized))
    );
    // Neither the admin nor the current updater can accept on the nominee's behalf.
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.admin),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.u1),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(s.client.get_updater(), Some(s.u1.clone()));
}

#[test]
fn acceptance_without_a_nomination_is_refused() {
    let s = setup();
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.u2),
        Err(Ok(Error::NoPendingRotation))
    );
    assert_eq!(s.client.get_updater(), Some(s.u1.clone()));
}

#[test]
fn only_the_admin_can_nominate_or_cancel() {
    let s = setup();
    assert_eq!(
        s.client.try_rotate_updater(&s.u1, &s.u2),
        Err(Ok(Error::Unauthorized))
    );
    assert_eq!(s.client.get_pending_updater(), None);

    s.client.rotate_updater(&s.admin, &s.u2);
    assert_eq!(
        s.client.try_cancel_updater_rotation(&s.u2),
        Err(Ok(Error::Unauthorized))
    );
    assert!(s.client.get_pending_updater().is_some());
}

#[test]
fn cancelled_rotation_cannot_be_accepted() {
    let s = setup();
    s.client.rotate_updater(&s.admin, &s.u2);
    s.client.cancel_updater_rotation(&s.admin);
    assert_eq!(s.client.get_pending_updater(), None);
    assert_eq!(
        s.client.try_cancel_updater_rotation(&s.admin),
        Err(Ok(Error::NoPendingRotation))
    );

    set_time(&s.env, T0 + UPDATER_ROTATION_DELAY);
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.u2),
        Err(Ok(Error::NoPendingRotation))
    );
    assert_eq!(s.client.get_updater(), Some(s.u1.clone()));
}

#[test]
fn renomination_replaces_the_nominee_and_restarts_the_delay() {
    let s = setup();
    s.client.rotate_updater(&s.admin, &s.u2);

    let u3 = Address::generate(&s.env);
    let t1 = T0 + UPDATER_ROTATION_DELAY / 2;
    set_time(&s.env, t1);
    s.client.rotate_updater(&s.admin, &u3);

    // The first nominee can no longer accept, even after its original delay.
    set_time(&s.env, T0 + UPDATER_ROTATION_DELAY);
    assert_eq!(
        s.client.try_accept_updater_rotation(&s.u2),
        Err(Ok(Error::Unauthorized))
    );
    // The new nominee waits a full delay from the re-nomination.
    assert_eq!(
        s.client.try_accept_updater_rotation(&u3),
        Err(Ok(Error::RotationDelayNotElapsed))
    );
    set_time(&s.env, t1 + UPDATER_ROTATION_DELAY);
    s.client.accept_updater_rotation(&u3);
    assert_eq!(s.client.get_updater(), Some(u3));
}

#[test]
fn revisions_and_admin_correction() {
    let s = setup();
    s.client.set_daily_index(&s.u1, &s.ng, &1, &100);

    // The updater cannot correct; the admin can, and it is logged.
    assert_eq!(
        s.client
            .try_admin_correct_daily_index(&s.u1, &s.ng, &1, &150),
        Err(Ok(Error::Unauthorized))
    );
    s.client
        .admin_correct_daily_index(&s.admin, &s.ng, &1, &150);
    assert_eq!(s.client.get_daily_index(&s.ng, &1), Some(150));

    // Append-only history with bounds; the admin correction records the old value.
    assert_eq!(s.client.get_revision_count(&s.ng, &1), 2);
    let first = s.client.get_revision(&s.ng, &1, &0).unwrap();
    assert_eq!(
        (first.value, first.updater, first.correction),
        (100, s.u1.clone(), false)
    );
    let second = s.client.get_revision(&s.ng, &1, &1).unwrap();
    assert_eq!(
        (
            second.value,
            second.old_value,
            second.updater,
            second.correction
        ),
        (150, 100, s.admin.clone(), true)
    );
    assert_eq!(s.client.get_revision(&s.ng, &1, &2), None);
}

// ── CT-37: correction authority transfer (nominate + accept, both auth'd) ──

#[test]
fn correction_authority_transfer_requires_auth_on_nomination_and_acceptance() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = T0);
    let id = env.register(KovaraIndex, ());
    let client = KovaraIndexClient::new(&env, &id);
    let (auth1, auth2, stranger) = (
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
    );

    client.set_correction_authority(&auth1);
    assert_eq!(client.get_correction_authority(), Some(auth1.clone()));

    // Stranger cannot nominate.
    assert_eq!(
        client.try_nominate_correction_authority(&stranger, &auth2),
        Err(Ok(Error::Unauthorized))
    );
    assert!(client.get_pending_correction_authority().is_none());

    // Current authority nominates (authenticated).
    client.nominate_correction_authority(&auth1, &auth2);
    let pending = client.get_pending_correction_authority().expect("pending");
    assert_eq!(pending.authority, auth2);
    assert_eq!(pending.effective_at, T0 + CORRECTION_AUTHORITY_ROTATION_DELAY);

    // Too early: nominee cannot accept yet.
    assert_eq!(
        client.try_accept_correction_authority(&auth2),
        Err(Ok(Error::AuthorityRotationDelayNotElapsed))
    );
    // Wrong nominee cannot accept.
    assert_eq!(
        client.try_accept_correction_authority(&stranger),
        Err(Ok(Error::Unauthorized))
    );
    // Authority unchanged until acceptance.
    assert_eq!(client.get_correction_authority(), Some(auth1.clone()));

    // After delay, nominee accepts (authenticated).
    set_time(&env, T0 + CORRECTION_AUTHORITY_ROTATION_DELAY);
    client.accept_correction_authority(&auth2);
    assert_eq!(client.get_correction_authority(), Some(auth2.clone()));
    assert!(client.get_pending_correction_authority().is_none());
}

#[test]
fn correction_authority_transfer_leaves_state_unchanged_on_denial() {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().with_mut(|l| l.timestamp = T0);
    let id = env.register(KovaraIndex, ());
    let client = KovaraIndexClient::new(&env, &id);
    let auth1 = Address::generate(&env);
    let auth2 = Address::generate(&env);
    client.set_correction_authority(&auth1);

    // Accept with nothing pending → no state change.
    assert_eq!(
        client.try_accept_correction_authority(&auth2),
        Err(Ok(Error::NoPendingAuthorityRotation))
    );
    assert_eq!(client.get_correction_authority(), Some(auth1));
}
