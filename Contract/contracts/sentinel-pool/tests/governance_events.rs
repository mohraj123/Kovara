//! #1094 / CT-19: governance and threshold changes are observable; unresolved slash cases view.

use kovara_sentinel_pool::{
    Error, SentinelPool, SentinelPoolClient, SlashEvidence, SlashOutcome,
};
use soroban_sdk::{
    testutils::{Address as _, Events as _},
    Address, Bytes, Env, String, Symbol,
};

fn evidence(env: &Env, id: &str) -> SlashEvidence {
    SlashEvidence {
        proof_ref: String::from_str(env, id),
        uri: String::from_str(env, "ipfs://evidence"),
        content_hash: Bytes::from_array(env, &[1; 32]),
    }
}

#[test]
fn governance_and_threshold_updates_emit_events() {
    let env = Env::default();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    env.mock_all_auths();
    client.initialize(&admin, &Address::generate(&env), &100, &10, &2);

    let before = env.events().all().events().len();
    client.set_governance(&admin, &Address::generate(&env));
    assert_eq!(env.events().all().events().len(), before + 1);

    client.set_threshold(&admin, &3);
    assert_eq!(env.events().all().events().len(), before + 2);
}

#[test]
fn initialization_and_min_stake_updates_emit_events() {
    let env = Env::default();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let governance = Address::generate(&env);
    env.mock_all_auths();

    client.initialize(&admin, &governance, &100, &10, &2);
    assert_eq!(env.events().all().events().len(), 1);

    client.set_min_stake(&admin, &200);
    assert_eq!(env.events().all().events().len(), 2);
}

#[test]
fn refused_calls_emit_nothing() {
    let env = Env::default();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let attacker = Address::generate(&env);
    env.mock_all_auths();
    client.initialize(&admin, &Address::generate(&env), &100, &10, &2);

    let before = env.events().all().events().len();
    assert!(client.try_set_governance(&attacker, &attacker).is_err());
    assert!(client.try_set_threshold(&attacker, &5).is_err());
    assert_eq!(env.events().all().events().len(), before);
}

#[test]
fn unresolved_slash_cases_excludes_resolved_and_pages() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let gov = Address::generate(&env);
    let sentinel = Address::generate(&env);
    client.initialize(&admin, &gov, &100, &0, &2);
    client.stake(&sentinel, &500);

    client.slash(&gov, &sentinel, &10, &evidence(&env, "p1"), &Symbol::new(&env, "fraud"));
    client.slash(&gov, &sentinel, &10, &evidence(&env, "p2"), &Symbol::new(&env, "fraud"));
    client.slash(&gov, &sentinel, &10, &evidence(&env, "p3"), &Symbol::new(&env, "fraud"));
    client.resolve_slash(&gov, &String::from_str(&env, "p2"), &true);

    let page1 = client.unresolved_slash_cases(&0, &1).unwrap();
    let page2 = client.unresolved_slash_cases(&1, &10).unwrap();
    assert_eq!(page1.len(), 1);
    assert_eq!(page1.get(0).unwrap().outcome, SlashOutcome::Pending);
    assert_eq!(page1.get(0).unwrap().evidence.proof_ref, String::from_str(&env, "p1"));
    assert_eq!(page2.len(), 1);
    assert_eq!(page2.get(0).unwrap().evidence.proof_ref, String::from_str(&env, "p3"));
    assert_eq!(client.try_unresolved_slash_cases(&0, &0), Err(Ok(Error::InvalidAmount)));
}
