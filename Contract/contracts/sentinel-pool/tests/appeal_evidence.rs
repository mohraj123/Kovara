use kovara_sentinel_pool::{
    Error, SentinelPool, SentinelPoolClient, SlashEvidence, SlashOutcome,
};
use soroban_sdk::{testutils::{Address as _, Events as _, Ledger as _}, Address, Bytes, Env, String, Symbol};

fn evidence(env: &Env, id: &str, hash_len: usize) -> SlashEvidence {
    let mut bytes = [9u8; 64];
    let mut v = soroban_sdk::Vec::new(env);
    for i in 0..hash_len { v.push_back(bytes[i % bytes.len()]); }
    SlashEvidence {
        proof_ref: String::from_str(env, id),
        uri: String::from_str(env, "ipfs://evidence"),
        content_hash: Bytes::from_array(env, &[7u8; 32]).slice(0..hash_len as u32),
    }
}

#[test]
fn slash_rejects_short_evidence_hash_before_state_change() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let gov = Address::generate(&env);
    let sentinel = Address::generate(&env);
    client.initialize(&admin, &gov, &100, &0, &2);
    client.set_min_evidence_hash_len(&admin, &16);
    client.stake(&sentinel, &200);

    let before = env.events().all().events().len();
    let res = client.try_slash(&gov, &sentinel, &10, &evidence(&env, "p1", 8), &Symbol::new(&env, "fraud"));
    assert_eq!(res, Err(Ok(Error::EvidenceHashTooShort)));
    assert_eq!(client.balance(&sentinel), 200);
    assert_eq!(env.events().all().events().len(), before);
}

#[test]
fn add_slash_evidence_emits_event_and_keeps_original_record() {
    let env = Env::default();
    env.mock_all_auths();
    let id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &id);
    let admin = Address::generate(&env);
    let gov = Address::generate(&env);
    let sentinel = Address::generate(&env);
    client.initialize(&admin, &gov, &100, &0, &2);
    client.stake(&sentinel, &200);

    let original = evidence(&env, "p1", 32);
    client.slash(&gov, &sentinel, &10, &original, &Symbol::new(&env, "fraud"));
    let before = env.events().all().events().len();
    let added = SlashEvidence { proof_ref: String::from_str(&env, "p1"), uri: String::from_str(&env, "ipfs://more"), content_hash: Bytes::from_array(&env, &[8u8; 32]) };
    client.add_slash_evidence(&sentinel, &String::from_str(&env, "p1"), &added);

    let record = client.slash_record(&String::from_str(&env, "p1")).unwrap();
    assert_eq!(record.outcome, SlashOutcome::Pending);
    assert_eq!(record.evidence.uri, String::from_str(&env, "ipfs://evidence"));
    assert_eq!(env.events().all().events().len(), before + 1);
}
