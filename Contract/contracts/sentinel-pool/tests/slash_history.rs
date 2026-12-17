use kovara_sentinel_pool::{
    Error, SentinelPool, SentinelPoolClient, SlashEvidence, SlashOutcome,
};
use soroban_sdk::{testutils::{Address as _, Ledger as _}, Address, Bytes, Env, String, Symbol};

fn evidence(env: &Env, id: &str) -> SlashEvidence {
//! CT-17 / CT-49: paginated slash history and stake lifecycle invariants.

use kovara_sentinel_pool::{
    Error, SentinelPool, SentinelPoolClient, SlashEvidence, SlashOutcome,
};
use soroban_sdk::{testutils::{Address as _, Ledger as _}, Address, Bytes, Env, String, Symbol};

fn evidence(env: &Env, proof: &str) -> SlashEvidence {
    SlashEvidence {
        proof_ref: String::from_str(env, id),
        uri: String::from_str(env, "ipfs://evidence"),
        content_hash: Bytes::from_array(env, &[7; 32]),
        content_hash: Bytes::from_array(env, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
    }
}

#[test]
fn slash_history_is_paginated_by_sentinel() {
fn slash_history_pages_are_stable_and_bounded() {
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
    client.initialize(&admin, &governance, &100, &0, &2);
    client.stake(&sentinel, &1_000);
    client.stake(&other, &1_000);

    client.slash(&governance, &sentinel, &10, &evidence(&env, "a"), &Symbol::new(&env, "fraud"));
    client.slash(&governance, &other, &10, &evidence(&env, "b"), &Symbol::new(&env, "fraud"));
    client.slash(&governance, &sentinel, &10, &evidence(&env, "c"), &Symbol::new(&env, "fraud"));

    let page1 = client.slash_history(&sentinel, &0, &1).unwrap();
    let page2 = client.slash_history(&sentinel, &1, &1).unwrap();
    assert_eq!(page1.len(), 1);
    assert_eq!(page2.len(), 1);
    assert_eq!(page1.get(0).unwrap().evidence.proof_ref, String::from_str(&env, "a"));
    assert_eq!(page2.get(0).unwrap().evidence.proof_ref, String::from_str(&env, "c"));
    assert_eq!(client.slash_history(&sentinel, &2, &1).unwrap().len(), 0);
    assert_eq!(client.try_slash_history(&sentinel, &0, &0), Err(Ok(Error::InvalidAmount)));
}

#[test]
fn property_stake_lifecycle_invariants_hold_across_sequences() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let governance = Address::generate(&env);
    let sentinel = Address::generate(&env);
    client.initialize(&admin, &governance, &50, &0, &2);

    let mut expected: i128 = 0;
    let mut state: u64 = 0xBADC0FFE;
    for i in 0..64u32 {
        env.ledger().with_mut(|l| l.sequence_number = 100 + i);
        state = state.wrapping_mul(1103515245).wrapping_add(12345);
        let op = state % 3;
        match op {
            0 => {
                let amount = ((state >> 8) % 30 + 1) as i128;
                if expected + amount >= 50 {
                    client.stake(&sentinel, &amount);
                    expected += amount;
                }
            }
            1 => {
                if expected > 50 {
                    let max_withdraw = expected - 50;
                    let amount = (((state >> 8) % (max_withdraw as u64)) + 1) as i128;
                    client.withdraw(&sentinel, &amount);
                    expected -= amount;
                }
            }
            _ => {
                if expected > 60 {
                    let amount = 10i128;
                    let proof = format!("p{}", i);
                    let res = client.try_slash(
                        &governance,
                        &sentinel,
                        &amount,
                        &evidence(&env, &proof),
                        &Symbol::new(&env, "fraud"),
                    );
                    if res.is_ok() {
                        expected -= amount;
                    }
                }
            }
        }

        let actual = client.balance(&sentinel);
        assert_eq!(actual, expected);
        assert!(actual >= 0);
        if actual > 0 {
            assert!(actual >= 50);
        }
    }
}
