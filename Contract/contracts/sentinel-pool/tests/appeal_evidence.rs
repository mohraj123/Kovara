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
    SentinelPool, SentinelPoolClient, SlashEvidence, SlashRecord,
    MAX_APPEAL_EVIDENCE_REF_BYTES, MAX_APPEAL_EVIDENCE_REFS,
};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    Address, Bytes, Env, String, Symbol,
};

fn setup() -> (Env, Address, Address, Address, SlashEvidence) {
    let env = Env::default();
    let contract_id = env.register_contract(None, SentinelPool);
    let client = SentinelPoolClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    let governance = Address::generate(&env);
    let sentinel = Address::generate(&env);
    let evidence = SlashEvidence {
        proof_ref: String::from_str(&env, "case-1"),
        uri: String::from_str(&env, "ipfs://kovara/original-proof"),
        content_hash: Bytes::from_slice(&env, &[0xab; 32]),
    };

    env.mock_all_auths();
    client.initialize(&admin, &governance, &100, &10, &2);
    client.set_appeal_window(&admin, &100);
    client.stake(&sentinel, &250);
    client.slash(
        &governance,
        &sentinel,
        &50,
        &evidence,
        &Symbol::new(&env, "fraud"),
    );

    (env, contract_id, sentinel, governance, evidence)
}

#[test]
fn appellant_can_append_bounded_references_before_the_deadline() {
    let (env, contract_id, sentinel, governance, evidence) = setup();
    let client = SentinelPoolClient::new(&env, &contract_id);
    let first = String::from_str(&env, "ipfs://kovara/appeal-1");
    let second = String::from_str(&env, "ipfs://kovara/appeal-2");

    client.append_appeal_evidence(&sentinel, &evidence.proof_ref, &first);
    client.append_appeal_evidence(&governance, &evidence.proof_ref, &second);

    let references = client.appeal_evidence(&evidence.proof_ref);
    assert_eq!(references.len(), 2);
    assert_eq!(references.get(0), Some(first));
    assert_eq!(references.get(1), Some(second));

    let too_long = String::from_bytes(
        &env,
        &[b'x'; (MAX_APPEAL_EVIDENCE_REF_BYTES + 1) as usize],
    );
    assert!(client
        .try_append_appeal_evidence(&sentinel, &evidence.proof_ref, &too_long)
        .is_err());

    for _ in 2..MAX_APPEAL_EVIDENCE_REFS {
        let reference = String::from_str(&env, "ipfs://kovara/more");
        client.append_appeal_evidence(&sentinel, &evidence.proof_ref, &reference);
    }
    let extra = String::from_str(&env, "ipfs://kovara/overflow");
    assert!(client
        .try_append_appeal_evidence(&sentinel, &evidence.proof_ref, &extra)
        .is_err());
}

#[test]
fn appending_evidence_after_the_deadline_is_refused() {
    let (env, contract_id, sentinel, _, evidence) = setup();
    let client = SentinelPoolClient::new(&env, &contract_id);
    let deadline = client
        .slash_record(&evidence.proof_ref)
        .expect("slash record exists")
        .appeal_deadline;
    env.ledger()
        .with_mut(|ledger| ledger.sequence_number = (deadline + 1) as u32);

    let reference = String::from_str(&env, "ipfs://kovara/late");
    assert!(client
        .try_append_appeal_evidence(&sentinel, &evidence.proof_ref, &reference)
        .is_err());
    assert_eq!(client.appeal_evidence(&evidence.proof_ref).len(), 0);
}

#[test]
fn a_non_party_cannot_append_appeal_evidence() {
    let (env, contract_id, _, _, evidence) = setup();
    let client = SentinelPoolClient::new(&env, &contract_id);
    let attacker = Address::generate(&env);
    let reference = String::from_str(&env, "ipfs://kovara/unauthorized");

    assert!(client
        .try_append_appeal_evidence(&attacker, &evidence.proof_ref, &reference)
        .is_err());
    assert_eq!(client.appeal_evidence(&evidence.proof_ref).len(), 0);
}

#[test]
fn supplementary_evidence_does_not_change_the_original_slash_proof() {
    let (env, contract_id, sentinel, _, evidence) = setup();
    let client = SentinelPoolClient::new(&env, &contract_id);
    let original: SlashRecord = client
        .slash_record(&evidence.proof_ref)
        .expect("slash record exists");
    let reference = String::from_str(&env, "ipfs://kovara/appeal");

    client.append_appeal_evidence(&sentinel, &evidence.proof_ref, &reference);

    let after = client
        .slash_record(&evidence.proof_ref)
        .expect("slash record still exists");
    assert_eq!(after.evidence, original.evidence);
    assert_eq!(after.evidence, evidence);
    assert_eq!(client.appeal_evidence(&evidence.proof_ref).len(), 1);
}
