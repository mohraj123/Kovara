use kovara_sentinel_pool::Error;

#[test]
fn error_codes_are_unique_within_the_sentinel_pool_contract() {
    let codes = [
        Error::InvalidStake as u32,
        Error::Unauthorized as u32,
        Error::StakeBelowMinimum as u32,
        Error::LockPeriodActive as u32,
        Error::InvalidThreshold as u32,
        Error::InvalidAmount as u32,
        Error::FraudProofAlreadyUsed as u32,
        Error::InsufficientBalance as u32,
        Error::NotGovernance as u32,
        Error::GovernanceNotConfigured as u32,
        Error::InvalidAppealWindow as u32,
        Error::AppealWindowClosed as u32,
        Error::AlreadyResolved as u32,
        Error::UnknownProof as u32,
        Error::InvalidEvidence as u32,
    ];

    for (index, code) in codes.iter().enumerate() {
        assert!(
            !codes[..index].contains(code),
            "SentinelPool error code {code} is reused"
        );
    }
}
