use kovara_sentinel_pool::{
    Error, SentinelPool, SentinelPoolClient, SlashEvidence, SlashOutcome,
};
use soroban_sdk::{testutils::{Address as _, Ledger as _}, Address, Bytes, Env, String, Symbol};

fn evidence(env: &Env, id: &str) -> SlashEvidence {
    SlashEvidence {
        proof_ref: String::from_str(env, id),
        uri: String::from_str(env, "ipfs://evidence"),
        content_hash: Bytes::from_array(env, &[7; 32]),
    }
}

#[test]
fn slash_history_is_paginated_by_sentinel() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let gov = Address::generate(&env);
    let sentinel = Address::generate(&env);
    let other = Address::generate(&env);
    client.initialize(&admin, &gov, &100, &0, &2);
    client.stake(&sentinel, &500);
    client.stake(&other, &500);

    client.slash(&gov, &sentinel, &10, &evidence(&env, "s1"), &Symbol::new(&env, "fraud"));
    env.ledger().with_mut(|l| l.sequence_number += 1);
    client.slash(&gov, &other, &10, &evidence(&env, "o1"), &Symbol::new(&env, "fraud"));
    env.ledger().with_mut(|l| l.sequence_number += 1);
    client.slash(&gov, &sentinel, &10, &evidence(&env, "s2"), &Symbol::new(&env, "fraud"));

    let page1 = client.slash_history(&sentinel, &0, &1).unwrap();
    let page2 = client.slash_history(&sentinel, &1, &1).unwrap();
    assert_eq!(page1.len(), 1);
    assert_eq!(page2.len(), 1);
    assert_eq!(page1.get(0).unwrap().evidence.proof_ref, String::from_str(&env, "s1"));
    assert_eq!(page2.get(0).unwrap().evidence.proof_ref, String::from_str(&env, "s2"));
    assert_eq!(client.slash_history(&sentinel, &2, &1).unwrap().len(), 0);
    assert_eq!(client.try_slash_history(&sentinel, &0, &0), Err(Ok(Error::InvalidAmount)));
}
