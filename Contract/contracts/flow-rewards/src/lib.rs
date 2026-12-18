#![no_std]
//! FlowRewards: grant, claim, revoke, reverse, archive, administer, and pause
//! reward grants.
// shortcut: legacy Events::publish emits a deprecation warning; migrate to
// #[contractevent] when the event schemas are revised.
#![allow(deprecated)]

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, Env, Map,
    Symbol, Vec,
};

pub const ROLE_SUBMITTER: Symbol = symbol_short!("submitter");
pub const ROLE_VERIFIER: Symbol = symbol_short!("verifier");
pub const SUPPORTED_ROLES: [Symbol; 2] = [ROLE_SUBMITTER, ROLE_VERIFIER];
pub const MAX_BATCH: u32 = 20;
pub const MAX_GRANT_HISTORY: u32 = 100;
pub const MAX_ARCHIVE_BATCH: u32 = 20;
pub const MAX_HISTORY_PAGE_SIZE: u32 = 50;
pub const SCHEMA_VERSION: u32 = 1;

pub const REVOCATION_REASON_UNSPECIFIED: u32 = 0;
pub const REVOCATION_REASON_FRAUDULENT_GRANT: u32 = 1;
pub const REVOCATION_REASON_POLICY_VIOLATION: u32 = 2;
pub const REVOCATION_REASON_ADMINISTRATIVE_CORRECTION: u32 = 3;

const HISTORY_TTL_THRESHOLD: u32 = 100;
const HISTORY_TTL_EXTEND_TO: u32 = 500_000;
const INSTANCE_TTL_THRESHOLD: u32 = 100;
const INSTANCE_TTL_EXTEND_TO: u32 = 500_000;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    /// Asset is not on the configured allowlist (CT-40).
    AssetNotAllowed = 60,

    InvalidAmount = 1,
    UnsupportedRole = 2,
    DuplicateGrant = 3,
    NothingToClaim = 4,
    InsufficientTreasury = 5,
    InsufficientClaimable = 6,
    InvalidBatchSize = 7,
    GrantNotFound = 8,
    GrantAlreadyClaimed = 9,
    GrantAlreadyRevoked = 10,
    InvalidPageSize = 11,
    HistoryFull = 12,
    GrantIdNotSequential = 13,
    InvalidArchiveLimit = 14,
    ArithmeticOverflow = 15,
    Unauthorized = 16,
    GrantsPaused = 17,
    GrantPaused = 18,
    /// A partial reversal is larger than the grant's remaining unclaimed,
    /// unrevoked balance.
    ReversalExceedsGrant = 19,
    UnsupportedSchemaVersion = 20,
    InvalidRevocationReason = 21,
    InvalidStorageLayout = 22,
    GrantExpired = 23,
    InvalidExpiry = 24,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Granted,
    /// Lifetime granted per `(recipient, role, asset)`, net of revocations.
    /// Kept alongside `Granted` so the aggregate view keeps its original
    /// key layout and meaning: the aggregate is the sum over all roles.
    GrantedByRole,
    Claimed,
    Treasury,
    GrantId(u64),
    GrantRecord(u64),
    /// Role attached to a grant at creation time, so a later revocation can
    /// reduce the same role's total rather than an unrelated one.
    GrantRole(u64),
    Admin,
    PendingAdmin,
    RecipientIndex(Address),
    GrantIds,
    FirstGrantId,
    LastGrantId,
    ArchivedTotals,
    Paused,
    Pauser,
    PendingPauser,
    RevocationReasons(u64),
    LegacyTimestamp(u64),
    SchemaVersion,
    GrantExpiry(u64),
    /// Ordered list of reward asset contract addresses (CT-40).
    AssetAllowlist,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantRecord {
    pub recipient: Address,
    pub asset: Address,
    pub amount: i128,
    pub claimed: i128,
    pub revoked: i128,
    /// Ledger timestamp at the moment the grant was recorded.
    pub granted_at: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacyGrantRecord {
    pub recipient: Address,
    pub asset: Address,
    pub amount: i128,
    pub claimed: i128,
    pub revoked: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchivedTotals {
    pub grant_count: u64,
    pub granted: i128,
    pub claimed: i128,
    pub revoked: i128,
}

impl ArchivedTotals {
    fn zero() -> Self {
        Self { grant_count: 0, granted: 0, claimed: 0, revoked: 0 }
    }
}

#[contract]
pub struct FlowRewards;

fn balances(env: &Env, key: &DataKey) -> Map<(Address, Address), i128> {
    env.storage().instance().get(key).unwrap_or_else(|| Map::new(env))
}

fn role_balances(env: &Env) -> Map<(Address, Symbol, Address), i128> {
    env.storage()
        .instance()
        .get(&DataKey::GrantedByRole)
        .unwrap_or_else(|| Map::new(env))
}

fn treasury(env: &Env) -> Map<Address, i128> {
    env.storage()
        .instance()
        .get(&DataKey::Treasury)
        .unwrap_or_else(|| Map::new(env))
}

fn grant_ids(env: &Env) -> Vec<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::GrantIds)
        .unwrap_or_else(|| Vec::new(env))
}

fn grant_id_processed(env: &Env, grant_id: u64) -> bool {
    if env.storage().persistent().has(&DataKey::GrantId(grant_id)) {
        return true;
    }

    let first: Option<u64> = env.storage().instance().get(&DataKey::FirstGrantId);
    let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
    matches!((first, last), (Some(first), Some(last)) if grant_id >= first && grant_id <= last)
}

fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_TTL_THRESHOLD, INSTANCE_TTL_EXTEND_TO);
}

fn extend_history_ttl(env: &Env, key: &DataKey) {
    env.storage().persistent().extend_ttl(
        key,
        HISTORY_TTL_THRESHOLD,
        HISTORY_TTL_EXTEND_TO,
    );
}

fn push_recipient_index(env: &Env, recipient: &Address, grant_id: u64) {
    let key = DataKey::RecipientIndex(recipient.clone());
    let mut index: Vec<u64> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| Vec::new(env));
    index.push_back(grant_id);
    env.storage().persistent().set(&key, &index);
    extend_history_ttl(env, &key);
}

#[contractimpl]
impl FlowRewards {
    pub fn fund_treasury(
        env: Env,
        admin: Address,
        asset: Address,
        amount: i128,
    ) -> Result<(), Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);

        let mut funds = treasury(&env);
        let current = funds.get(asset.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset, updated);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        Ok(())
    }

    pub fn grant(
        env: Env,
        admin: Address,
        recipient: Address,
        asset: Address,
        role: Symbol,
        amount: i128,
        grant_id: u64,
    ) -> Result<(), Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        if !Self::is_supported_role(&role) { return Err(Error::UnsupportedRole); }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);
        Self::apply_grant(&env, recipient, asset, role, amount, grant_id)
    }

    pub fn grant_batch(
        env: Env,
        admin: Address,
        entries: Vec<(Address, Symbol, Address, i128, u64)>,
    ) -> Result<(), Error> {
        if entries.is_empty() || entries.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        for (_, role, _, amount, _) in entries.iter() {
            if amount <= 0 { return Err(Error::InvalidAmount); }
            if !Self::is_supported_role(&role) { return Err(Error::UnsupportedRole); }
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);

        for (recipient, role, asset, amount, grant_id) in entries.iter() {
            Self::apply_grant(&env, recipient, asset, role, amount, grant_id)?;
        }
        Ok(())
    }

    pub fn preview_grant_batch(
        env: Env,
        entries: Vec<(Address, Symbol, Address, i128, u64)>,
    ) -> Result<bool, Error> {
        if entries.is_empty() || entries.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        let mut seen: Map<u64, bool> = Map::new(&env);
        let mut simulated_ids = grant_ids(&env);
        let mut last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);

        for (_, role, asset, amount, grant_id) in entries.iter() {
            if amount <= 0 { return Err(Error::InvalidAmount); }
            if !Self::is_supported_role(&role) { return Err(Error::UnsupportedRole); }
            if seen.get(grant_id).unwrap_or(false) || grant_id_processed(&env, grant_id) {
                return Err(Error::DuplicateGrant);
            }
            seen.set(grant_id, true);

            match last {
                Some(last_id) => {
                    let next = last_id.checked_add(1).ok_or(Error::GrantIdNotSequential)?;
                    if grant_id != next { return Err(Error::GrantIdNotSequential); }
                    last = Some(grant_id);
                }
                None => { last = Some(grant_id); }
            }

            if simulated_ids.len() >= MAX_GRANT_HISTORY {
                let mut has_settled = false;
                for existing in simulated_ids.iter() {
                    if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&DataKey::GrantRecord(existing)) {
                        if record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount {
                            has_settled = true;
                            break;
                        }
                    }
                }
                if !has_settled { return Err(Error::HistoryFull); }
            }

            let available = treasury(&env).get(asset.clone()).unwrap_or(0);
            if amount > available { return Err(Error::InsufficientTreasury); }
            simulated_ids.push_back(grant_id);
        }
        Ok(true)
    }

    /// Pause new reward grants. Existing balances and totals are unchanged.
    pub fn pause_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_pauser(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &true);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, true),
        );
        Ok(())
    }

    /// Resume reward grants. Pausing has no effect on lifetime totals.
    pub fn resume_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_pauser(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &false);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, false),
        );
        Ok(())
    }

    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::pause_grants(env, admin)
    }

    pub fn resume(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn grants_paused(env: Env) -> bool {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Paused).unwrap_or(false)
    }

    pub fn is_paused(env: Env) -> bool {
        Self::grants_paused(env)
    }

    
    // ── Cross-contract asset allowlist (CT-40) ─────────────────────────────
    //
    // Configuration expectation: when non-empty, only listed SAC/token
    // addresses may be used as reward assets. An empty allowlist means
    // unrestricted (same semantics as country allowlists elsewhere).
    // Rejection: unknown assets return `Error::AssetNotAllowed` before any
    // balance mutation.

    /// Replace the reward-asset allowlist. Admin-only.
    pub fn set_asset_allowlist(env: Env, admin: Address, assets: Vec<Address>) -> Result<(), Error> {
        admin.require_auth();
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::AssetAllowlist, &assets);
        env.events().publish((soroban_sdk::symbol_short!("asset_al"),), assets.len());
        Ok(())
    }

    /// Current asset allowlist. Empty = unrestricted.
    pub fn get_asset_allowlist(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::AssetAllowlist)
            .unwrap_or_else(|| Vec::new(&env))
    }

    /// Whether `asset` is permitted. Empty allowlist allows all.
    pub fn is_asset_allowed(env: Env, asset: Address) -> bool {
        let list = Self::get_asset_allowlist(env.clone());
        if list.is_empty() {
            return true;
        }
        for i in 0..list.len() {
            if list.get(i).unwrap() == asset {
                return true;
            }
        }
        false
    }

    /// Guard used by claim/grant paths: refuse assets not on the allowlist.
    pub fn require_asset_allowed(env: &Env, asset: &Address) -> Result<(), Error> {
        if Self::is_asset_allowed(env.clone(), asset.clone()) {
            Ok(())
        } else {
            Err(Error::AssetNotAllowed)
        }
    }

pub fn set_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        if old.is_some() { return Err(Error::Unauthorized); }
        new_admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("admin"), symbol_short!("changed")),
            (old, new_admin),
        );
        Ok(())
    }

    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingAdmin, &new_admin);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        new_admin.require_auth();
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        match pending {
            Some(pending) if pending == new_admin => {
                let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
                env.storage().instance().set(&DataKey::Admin, &new_admin);
                env.storage().instance().remove(&DataKey::PendingAdmin);
                extend_instance_ttl(&env);
                env.events().publish(
                    (symbol_short!("admin"), symbol_short!("changed")),
                    (old, new_admin),
                );
                Ok(())
            }
            _ => Err(Error::Unauthorized),
        }
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    pub fn admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Admin)
    }

    pub fn propose_pauser(
        env: Env,
        admin: Address,
        new_pauser: Address,
    ) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingPauser, &new_pauser);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn accept_pauser(env: Env, new_pauser: Address) -> Result<(), Error> {
        new_pauser.require_auth();
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingPauser);
        match pending {
            Some(pending) if pending == new_pauser => {
                env.storage().instance().set(&DataKey::Pauser, &new_pauser);
                env.storage().instance().remove(&DataKey::PendingPauser);
                extend_instance_ttl(&env);
                env.events().publish(
                    (symbol_short!("pauser"), symbol_short!("changed")),
                    new_pauser,
                );
                Ok(())
            }
            _ => Err(Error::Unauthorized),
        }
    }

    pub fn pauser(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Pauser)
    }

    pub fn pending_pauser(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PendingPauser)
    }

    pub fn schema_version(env: Env) -> Option<u32> {
        env.storage().instance().get(&DataKey::SchemaVersion)
    }

    pub fn expected_schema_version() -> u32 {
        SCHEMA_VERSION
    }

    /// Migrate existing storage to the current schema.
    ///
    /// Unversioned deployments may contain either five-field grant records
    /// (without timestamps) or the current timestamped records. Old records
    /// are upgraded with an unknown timestamp; timestamped records are kept.
    pub fn migrate(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;

        match env.storage().instance().get::<_, u32>(&DataKey::SchemaVersion) {
            Some(version) if version == SCHEMA_VERSION => return Ok(()),
            Some(_) => return Err(Error::UnsupportedSchemaVersion),
            None => {}
        }

        for grant_id in grant_ids(&env).iter() {
            let key = DataKey::GrantRecord(grant_id);
            match env.storage().persistent().try_get::<_, GrantRecord>(&key) {
                Ok(Some(_)) | Ok(None) => {}
                Err(_) => {
                    let legacy = env
                        .storage()
                        .persistent()
                        .try_get::<_, LegacyGrantRecord>(&key)
                        .map_err(|_| Error::InvalidStorageLayout)?
                        .ok_or(Error::InvalidStorageLayout)?;
                    env.storage().persistent().set(&key, &GrantRecord {
                        recipient: legacy.recipient,
                        asset: legacy.asset,
                        amount: legacy.amount,
                        claimed: legacy.claimed,
                        revoked: legacy.revoked,
                        granted_at: 0,
                    });
                    let timestamp_key = DataKey::LegacyTimestamp(grant_id);
                    env.storage().persistent().set(&timestamp_key, &true);
                    extend_history_ttl(&env, &key);
                    extend_history_ttl(&env, &timestamp_key);
                }
            }
        }

        env.storage().instance().set(&DataKey::SchemaVersion, &SCHEMA_VERSION);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn archive_history(env: Env, limit: u32) -> Result<u32, Error> {
        if limit == 0 || limit > MAX_ARCHIVE_BATCH { return Err(Error::InvalidArchiveLimit); }
        extend_instance_ttl(&env);
        let ids = grant_ids(&env);
        let mut retained = Vec::new(&env);
        let mut archived = 0u32;

        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            match env.storage().persistent().get::<_, GrantRecord>(&key) {
                Some(record) if archived < limit && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount => {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(&env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    env.storage().persistent().remove(&DataKey::GrantRole(grant_id));
                    env.storage()
                        .persistent()
                        .remove(&DataKey::LegacyTimestamp(grant_id));
                    archived += 1;
                }
                Some(_) => retained.push_back(grant_id),
                None => {}
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(&env, &DataKey::GrantIds);
        Ok(archived)
    }

    pub fn claim(env: Env, recipient: Address, asset: Address, amount: i128) -> Result<(), Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        recipient.require_auth();
        extend_instance_ttl(&env);
        if amount > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
            return Err(Error::InsufficientClaimable);
        }

        let mut remaining = amount;
        let index_key = DataKey::RecipientIndex(recipient.clone());
        let ids: Vec<u64> = env.storage().persistent().get(&index_key).unwrap_or_else(|| Vec::new(&env));
        for grant_id in ids.iter() {
            if remaining == 0 { break; }
            let key = DataKey::GrantRecord(grant_id);
            let mut record: GrantRecord = match env.storage().persistent().get(&key) { Some(r) => r, None => continue };
            if record.recipient != recipient || record.asset != asset { continue; }
            if let Some(expires_at) = env.storage().persistent().get::<_, u64>(&DataKey::GrantExpiry(grant_id)) {
                if env.ledger().timestamp() >= expires_at { continue; }
            }
            let unclaimed = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).unwrap_or(0);
            if unclaimed <= 0 { continue; }
            let take = remaining.min(unclaimed);
            record.claimed = record.claimed.checked_add(take).ok_or(Error::ArithmeticOverflow)?;
            remaining = remaining.checked_sub(take).ok_or(Error::ArithmeticOverflow)?;
            env.storage().persistent().set(&key, &record);
            extend_history_ttl(&env, &key);
        }

        let mut claimed = balances(&env, &DataKey::Claimed);
        let balance_key = (recipient, asset);
        let current = claimed.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        claimed.set(balance_key, updated);
        env.storage().instance().set(&DataKey::Claimed, &claimed);
        Ok(())
    }

    pub fn claim_batch(
        env: Env,
        recipient: Address,
        claims: Vec<(Address, i128)>,
    ) -> Result<(), Error> {
        if claims.is_empty() || claims.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        recipient.require_auth();
        extend_instance_ttl(&env);

        let mut seen: Map<Address, bool> = Map::new(&env);
        let mut total_by_asset: Map<Address, i128> = Map::new(&env);
        for (asset, amount) in claims.iter() {
            if amount <= 0 { return Err(Error::InvalidAmount); }
            if seen.get(asset.clone()).unwrap_or(false) { return Err(Error::DuplicateGrant); }
            seen.set(asset.clone(), true);
            let current = total_by_asset.get(asset.clone()).unwrap_or(0);
            let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
            if updated > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
                return Err(Error::InsufficientClaimable);
            }
            total_by_asset.set(asset, updated);
        }

        for (asset, amount) in claims.iter() {
            Self::claim(env.clone(), recipient.clone(), asset, amount)?;
        }
        Ok(())
    }

    pub fn claimable_by_asset(env: Env, recipient: Address) -> Vec<(Address, i128)> {
        extend_instance_ttl(&env);
        let granted = balances(&env, &DataKey::Granted);
        let mut out = Vec::new(&env);
        let keys = granted.keys();
        let mut i: u32 = 0;
        let total = keys.len();
        while i < total {
            let key = keys.get(i).unwrap();
            if key.0 == recipient {
                let amount = Self::claimable(env.clone(), recipient.clone(), key.1.clone());
                if amount > 0 {
                    out.push_back((key.1.clone(), amount));
                }
            }
            i += 1;
        }
        out
    }

    pub fn revoke(env: Env, admin: Address, grant_id: u64) -> Result<i128, Error> {
        Self::revoke_with_code(env, admin, grant_id, REVOCATION_REASON_UNSPECIFIED)
    }

    pub fn revoke_with_reason(
        env: Env,
        admin: Address,
        grant_id: u64,
        reason_code: u32,
    ) -> Result<i128, Error> {
        if !matches!(
            reason_code,
            REVOCATION_REASON_FRAUDULENT_GRANT
                | REVOCATION_REASON_POLICY_VIOLATION
                | REVOCATION_REASON_ADMINISTRATIVE_CORRECTION
        ) {
            return Err(Error::InvalidRevocationReason);
        }
        Self::revoke_with_code(env, admin, grant_id, reason_code)
    }

    fn revoke_with_code(
        env: Env,
        admin: Address,
        grant_id: u64,
        reason_code: u32,
    ) -> Result<i128, Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        // The role recorded at grant time identifies which role total to
        // reduce. Grants created before role tracking have no role marker;
        // their aggregate total is still corrected, and no role total is
        // guessed at. All arithmetic here precedes any write.
        let role_totals = match env
            .storage()
            .persistent()
            .get::<_, Symbol>(&DataKey::GrantRole(grant_id))
        {
            Some(role) => {
                let mut by_role = role_balances(&env);
                let role_key = (record.recipient.clone(), role, record.asset.clone());
                let role_current = by_role.get(role_key.clone()).unwrap_or(0);
                let role_updated = role_current
                    .checked_sub(reclaimable)
                    .ok_or(Error::ArithmeticOverflow)?;
                by_role.set(role_key, role_updated);
                Some(by_role)
            }
            None => None,
        };

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        let mut reasons: Vec<(u32, i128)> = env
            .storage()
            .persistent()
            .get(&DataKey::RevocationReasons(grant_id))
            .unwrap_or_else(|| Vec::new(&env));
        reasons.push_back((reason_code, reclaimable));

        env.storage().instance().set(&DataKey::Granted, &granted);
        if let Some(by_role) = role_totals {
            env.storage().instance().set(&DataKey::GrantedByRole, &by_role);
        }
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        env.storage()
            .persistent()
            .set(&DataKey::RevocationReasons(grant_id), &reasons);
        extend_history_ttl(&env, &key);
        extend_history_ttl(&env, &DataKey::RevocationReasons(grant_id));
        Ok(reclaimable)
    }

    /// Reverse part of an existing grant. Authorised admin only.
    ///
    /// The reversal is keyed to the original `grant_id`, so it can never touch
    /// an unrelated grant. `amount` must be positive and no larger than the
    /// grant's remaining unclaimed, unrevoked balance:
    ///
    /// * a fully claimed grant is rejected with `Error::GrantAlreadyClaimed`;
    /// * a fully reversed grant (or any grant with no remaining balance) is
    ///   rejected with `Error::GrantAlreadyRevoked`, so the same grant cannot
    ///   be reversed twice beyond its original amount;
    /// * an `amount` above the remaining balance is rejected with
    ///   `Error::ReversalExceedsGrant`.
    ///
    /// All checks run before any write, so a rejected reversal leaves the
    /// record, aggregate/role totals and treasury untouched. On success the
    /// reversed amount is added to `GrantRecord::revoked`, removed from the
    /// recipient's granted totals and returned to the treasury, and a
    /// `grants/reversed` event is emitted.
    pub fn reverse_grant(
        env: Env,
        admin: Address,
        grant_id: u64,
        amount: i128,
    ) -> Result<i128, Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);

        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::GrantNotFound)?;

        let remaining = record
            .amount
            .checked_sub(record.claimed)
            .and_then(|v| v.checked_sub(record.revoked))
            .ok_or(Error::ArithmeticOverflow)?;

        if remaining <= 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }
        if amount > remaining { return Err(Error::ReversalExceedsGrant); }

        // Compute every derived value before any write so a failure cannot
        // leave a partial update behind.
        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(amount).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        // Mirror `revoke`: reduce the role total recorded at grant time. Grants
        // created before role tracking have no role marker, so their aggregate
        // total is still corrected and no role total is guessed at.
        let role_totals = match env
            .storage()
            .persistent()
            .get::<_, Symbol>(&DataKey::GrantRole(grant_id))
        {
            Some(role) => {
                let mut by_role = role_balances(&env);
                let role_key = (record.recipient.clone(), role, record.asset.clone());
                let role_current = by_role.get(role_key.clone()).unwrap_or(0);
                let role_updated = role_current
                    .checked_sub(amount)
                    .ok_or(Error::ArithmeticOverflow)?;
                by_role.set(role_key, role_updated);
                Some(by_role)
            }
            None => None,
        };

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;

        env.storage().instance().set(&DataKey::Granted, &granted);
        if let Some(by_role) = role_totals {
            env.storage().instance().set(&DataKey::GrantedByRole, &by_role);
        }
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        extend_history_ttl(&env, &key);

        env.events().publish(
            (symbol_short!("grants"), symbol_short!("reversed")),
            (record.recipient, amount, grant_id),
        );
        Ok(amount)
    }

    pub fn total_granted(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Granted).get((recipient, asset)).unwrap_or(0)
    }

    /// Granted amount for one `(recipient, asset, role)` triple, net of
    /// revocations. The aggregate `total_granted` remains the sum of the
    /// supported roles' totals, so existing callers see unchanged values.
    pub fn total_granted_by_role(
        env: Env,
        recipient: Address,
        asset: Address,
        role: Symbol,
    ) -> i128 {
        extend_instance_ttl(&env);
        role_balances(&env).get((recipient, role, asset)).unwrap_or(0)
    }

    pub fn total_claimed(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0)
    }

    pub fn claimable(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        let granted = balances(&env, &DataKey::Granted).get((recipient.clone(), asset.clone())).unwrap_or(0);
        let claimed = balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0);
        granted.checked_sub(claimed).unwrap_or(0)
    }

    pub fn treasury_balance(env: Env, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        treasury(&env).get(asset).unwrap_or(0)
    }

    pub fn is_grant_processed(env: Env, grant_id: u64) -> bool {
        extend_instance_ttl(&env);
        grant_id_processed(&env, grant_id)
    }

    pub fn archived_totals(env: Env, recipient: Address, asset: Address) -> ArchivedTotals {
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .get::<_, Map<(Address, Address), ArchivedTotals>>(&DataKey::ArchivedTotals)
            .and_then(|totals| totals.get((recipient, asset)))
            .unwrap_or_else(ArchivedTotals::zero)
    }

    pub fn archived_totals_page(
        env: Env,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<((Address, Address), ArchivedTotals)>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE {
            return Err(Error::InvalidPageSize);
        }
        extend_instance_ttl(&env);
        let totals: Map<(Address, Address), ArchivedTotals> = env
            .storage()
            .instance()
            .get(&DataKey::ArchivedTotals)
            .unwrap_or_else(|| Map::new(&env));
        let keys = totals.keys();
        let total = keys.len();
        let mut page = Vec::new(&env);
        if offset >= total {
            return Ok(page);
        }
        let end = (offset + limit).min(total);
        let mut i = offset;
        while i < end {
            let key = keys.get(i).unwrap();
            if let Some(value) = totals.get(key.clone()) {
                page.push_back((key, value));
            }
            i += 1;
        }
        Ok(page)
    }

    pub fn set_grant_expiry(
        env: Env,
        admin: Address,
        grant_id: u64,
        expires_at: u64,
    ) -> Result<(), Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        if expires_at == 0 { return Err(Error::InvalidExpiry); }
        let key = DataKey::GrantRecord(grant_id);
        let _record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        env.storage().persistent().set(&DataKey::GrantExpiry(grant_id), &expires_at);
        extend_history_ttl(&env, &DataKey::GrantExpiry(grant_id));
        Ok(())
    }

    pub fn grant_expiry(env: Env, grant_id: u64) -> Option<u64> {
        env.storage().persistent().get(&DataKey::GrantExpiry(grant_id))
    }

    pub fn expire_grant(env: Env, grant_id: u64) -> Result<i128, Error> {
        extend_instance_ttl(&env);
        let expires_at: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::GrantExpiry(grant_id))
            .ok_or(Error::InvalidExpiry)?;
        let now = env.ledger().timestamp();
        if now < expires_at { return Err(Error::InvalidExpiry); }
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let role_totals = match env.storage().persistent().get::<_, Symbol>(&DataKey::GrantRole(grant_id)) {
            Some(role) => {
                let mut by_role = role_balances(&env);
                let role_key = (record.recipient.clone(), role, record.asset.clone());
                let role_current = by_role.get(role_key.clone()).unwrap_or(0);
                let role_updated = role_current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
                by_role.set(role_key, role_updated);
                Some(by_role)
            }
            None => None,
        };

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        let mut reasons: Vec<(u32, i128)> = env
            .storage()
            .persistent()
            .get(&DataKey::RevocationReasons(grant_id))
            .unwrap_or_else(|| Vec::new(&env));
        reasons.push_back((REVOCATION_REASON_ADMINISTRATIVE_CORRECTION, reclaimable));

        env.storage().instance().set(&DataKey::Granted, &granted);
        if let Some(by_role) = role_totals {
            env.storage().instance().set(&DataKey::GrantedByRole, &by_role);
        }
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        env.storage().persistent().set(&DataKey::RevocationReasons(grant_id), &reasons);
        env.storage().persistent().remove(&DataKey::GrantExpiry(grant_id));
        extend_history_ttl(&env, &key);
        extend_history_ttl(&env, &DataKey::RevocationReasons(grant_id));
        Ok(reclaimable)
    }

    pub fn revoked_amount(env: Env, grant_id: u64) -> i128 {
        let record: Option<GrantRecord> = env.storage().persistent().get(&DataKey::GrantRecord(grant_id));
        record.map(|r| r.revoked).unwrap_or(0)
    }

    /// Ledger timestamp recorded when `grant_id` was created, or `None` if the
    /// record does not exist (never granted or archived).
    pub fn grant_timestamp(env: Env, grant_id: u64) -> Option<u64> {
        if env
            .storage()
            .persistent()
            .has(&DataKey::LegacyTimestamp(grant_id))
        {
            return None;
        }
        let record: Option<GrantRecord> = env.storage().persistent().get(&DataKey::GrantRecord(grant_id));
        record.map(|r| r.granted_at)
    }

    pub fn revocation_reasons(env: Env, grant_id: u64) -> Vec<(u32, i128)> {
        env.storage()
            .persistent()
            .get(&DataKey::RevocationReasons(grant_id))
            .unwrap_or_else(|| Vec::new(&env))
    }

    pub fn reward_history(env: Env, recipient: Address, offset: u32, limit: u32) -> Result<Vec<GrantRecord>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE { return Err(Error::InvalidPageSize); }
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        let total = ids.len();
        let mut page = Vec::new(&env);
        if offset >= total { return Ok(page); }
        let end = (offset + limit).min(total);
        for i in offset..end {
            let grant_id = ids.get(i).unwrap();
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&DataKey::GrantRecord(grant_id)) {
                page.push_back(record);
            }
        }
        Ok(page)
    }

    pub fn grant_count(env: Env, recipient: Address) -> u32 {
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        ids.len()
    }

    fn require_active_admin(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin == *caller => Ok(()), _ => Err(Error::Unauthorized) }
    }

    fn require_active_pauser(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Pauser);
        match current {
            Some(pauser) if pauser == *caller => Ok(()),
            Some(_) => Err(Error::Unauthorized),
            None => Self::require_active_admin(env, caller),
        }
    }

    fn require_admin_if_configured(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin != *caller => Err(Error::Unauthorized), _ => Ok(()) }
    }

    fn require_grants_not_paused(env: &Env) -> Result<(), Error> {
        let paused: bool = env.storage().instance().get(&DataKey::Paused).unwrap_or(false);
        if paused { Err(Error::GrantsPaused) } else { Ok(()) }
    }

    fn is_supported_role(role: &Symbol) -> bool {
        SUPPORTED_ROLES.contains(role)
    }

    fn apply_grant(
        env: &Env,
        recipient: Address,
        asset: Address,
        role: Symbol,
        amount: i128,
        grant_id: u64,
    ) -> Result<(), Error> {
        if grant_id_processed(env, grant_id) { return Err(Error::DuplicateGrant); }

        let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
        let (first_id, last_id) = match last {
            Some(last) => {
                let next = last.checked_add(1).ok_or(Error::GrantIdNotSequential)?;
                if grant_id != next { return Err(Error::GrantIdNotSequential); }
                let first = env.storage().instance().get(&DataKey::FirstGrantId).unwrap_or(grant_id);
                (first, grant_id)
            }
            None => (grant_id, grant_id),
        };

        let mut ids = grant_ids(env);
        if ids.len() >= MAX_GRANT_HISTORY {
            Self::archive_settled_one(env, &mut ids)?;
            if ids.len() >= MAX_GRANT_HISTORY { return Err(Error::HistoryFull); }
        }

        let mut funds = treasury(env);
        let available = funds.get(asset.clone()).unwrap_or(0);
        if amount > available { return Err(Error::InsufficientTreasury); }

        let mut granted = balances(env, &DataKey::Granted);
        let balance_key = (recipient.clone(), asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        // The role total is additive alongside the aggregate: the aggregate
        // key layout and `total_granted` semantics stay exactly as before,
        // while each role can be queried independently.
        let mut by_role = role_balances(env);
        let role_key = (recipient.clone(), role.clone(), asset.clone());
        let role_current = by_role.get(role_key.clone()).unwrap_or(0);
        let role_updated = role_current
            .checked_add(amount)
            .ok_or(Error::ArithmeticOverflow)?;
        by_role.set(role_key, role_updated);

        let updated_funds = available.checked_sub(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset.clone(), updated_funds);

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::GrantedByRole, &by_role);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().instance().set(&DataKey::FirstGrantId, &first_id);
        env.storage().instance().set(&DataKey::LastGrantId, &last_id);

        let record_key = DataKey::GrantRecord(grant_id);
        env.storage().persistent().set(&record_key, &GrantRecord {
            recipient: recipient.clone(), asset, amount, claimed: 0, revoked: 0,
            granted_at: env.ledger().timestamp(),
        let granted_at = env.ledger().timestamp();
        let grant_expires_at: Option<u64> = None;
        let _ = grant_expires_at; // reserved for CT-21-compatible record evolution
        env.storage().persistent().set(&record_key, &GrantRecord {
            recipient: recipient.clone(), asset, amount, claimed: 0, revoked: 0,
            granted_at,
        });
        env.storage().persistent().set(&DataKey::GrantId(grant_id), &true);
        env.storage().persistent().set(&DataKey::GrantRole(grant_id), &role);
        extend_history_ttl(env, &record_key);
        extend_history_ttl(env, &DataKey::GrantId(grant_id));
        extend_history_ttl(env, &DataKey::GrantRole(grant_id));
        push_recipient_index(env, &recipient, grant_id);

        ids.push_back(grant_id);
        env.storage().persistent().set(&DataKey::GrantIds, &ids);
        extend_history_ttl(env, &DataKey::GrantIds);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("granted")),
            (recipient, role, amount, grant_id),
        );
        Ok(())
    }

    fn archive_settled_one(env: &Env, ids: &mut Vec<u64>) -> Result<(), Error> {
        let mut retained = Vec::new(env);
        let mut archived = false;
        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&key) {
                if !archived && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    env.storage().persistent().remove(&DataKey::GrantRole(grant_id));
                    env.storage()
                        .persistent()
                        .remove(&DataKey::LegacyTimestamp(grant_id));
                    archived = true;
                } else {
                    retained.push_back(grant_id);
                }
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(env, &DataKey::GrantIds);
        *ids = retained;
        Ok(())
    }
}

/*
#![no_std]
//! `FlowRewards` releases rewards to verified submitters and verifiers.
//!
//! # Paginated reward history (CT-10)
//!
//! Every call to `grant` appends the grant ID to a per-recipient index stored
//! in persistent storage under `DataKey::RecipientIndex(recipient)`. The index
//! is an append-only `Vec<u64>` so offset-based cursors are stable: a new grant
//! appended after a page was handed to a caller never shifts earlier entries,
//! so the caller can page forward without seeing duplicates or skips.
//!
//! `reward_history(recipient, offset, limit)` returns a bounded, deterministic
//! page of `GrantRecord`s:
//!
//! * `limit` must be `1..=MAX_HISTORY_PAGE_SIZE`; anything else returns
//!   `Error::InvalidPageSize`.
//! * `offset` is the zero-based position in the per-recipient index to start
//!   from. An offset past the end returns an empty `Vec`.
//! * The returned `Vec` contains at most `limit` entries.

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, Env, Map, Symbol,
    Vec,
};

// ── Constants ────────────────────────────────────────────────────────────────

/// Supported reward roles.
pub const ROLE_SUBMITTER: Symbol = symbol_short!("submitter");
pub const ROLE_VERIFIER: Symbol = symbol_short!("verifier");

/// Maximum number of grants accepted by one `grant_batch` call.
pub const MAX_BATCH: u32 = 20;
/// Maximum number of per-grant records retained at a time.
pub const MAX_GRANT_HISTORY: u32 = 100;
/// Maximum records that one archival call may process.
pub const MAX_ARCHIVE_BATCH: u32 = 20;

const HISTORY_TTL_THRESHOLD: u32 = 100;
const HISTORY_TTL_EXTEND_TO: u32 = 500_000;
const INSTANCE_TTL_THRESHOLD: u32 = 100;
const INSTANCE_TTL_EXTEND_TO: u32 = 500_000;

/// Maximum entries returned by one `reward_history` page.
pub const MAX_HISTORY_PAGE_SIZE: u32 = 50;

// ── Errors ───────────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    /// `amount` is zero or negative.
    InvalidAmount = 1,
    /// The role is not `submitter` or `verifier`.
    UnsupportedRole = 2,
    /// A grant with this ID was already processed.
    DuplicateGrant = 3,
    /// The recipient has nothing to claim.
    NothingToClaim = 4,
    /// The grant exceeds the treasury funds available for the asset.
    InsufficientTreasury = 5,
    /// The claim exceeds the recipient's claimable balance.
    InsufficientClaimable = 6,
    /// A grant batch is empty or larger than `MAX_BATCH`.
    InvalidBatchSize = 7,
    /// The grant ID was not found in storage.
    GrantNotFound = 8,
    /// The grant was already fully claimed.
    GrantAlreadyClaimed = 9,
    /// The grant was already fully revoked.
    GrantAlreadyRevoked = 10,
    /// A bounded page size was zero or above `MAX_HISTORY_PAGE_SIZE`.
    InvalidPageSize = 11,
    InsufficientTreasury = 5,
    InsufficientClaimable = 6,
    GrantNotFound = 7,
    GrantAlreadyClaimed = 8,
    GrantAlreadyRevoked = 9,
    HistoryFull = 10,
    GrantIdNotSequential = 11,
    InvalidArchiveLimit = 12,
    ArithmeticOverflow = 13,
    InvalidBatchSize = 14,
    /// A grant batch is empty or larger than `MAX_BATCH`.
    InvalidBatchSize = 10,
    /// The caller is not authorized to perform the admin operation.
    Unauthorized = 11,
}

// ── Storage keys ─────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    /// `Map<(Address, Address), i128>` — total granted per (recipient, asset).
    Granted,
    /// `Map<(Address, Address), i128>` — total claimed per (recipient, asset).
    Claimed,
    /// `Map<Address, i128>` — treasury funds per asset.
    Treasury,
    /// `bool` sentinel — marks a grant ID as processed (deduplication).
    GrantId(u64),
    /// `GrantRecord` — full record for a single grant.
    GrantRecord(u64),
    /// The current rewards admin.
    Admin,
    /// `Vec<u64>` — per-recipient append-only grant-ID index (CT-10).
    RecipientIndex(Address),
    GrantIds,
    FirstGrantId,
    LastGrantId,
    LegacyMaxGrantId,
    ArchivedTotals,
    Admin,
    /// The current rewards admin.
    Admin,
    /// The proposed rewards admin awaiting acceptance.
    PendingAdmin,
}

// ── Types ─────────────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantRecord {
    pub recipient: Address,
    pub asset: Address,
    pub amount: i128,
    pub claimed: i128,
    pub revoked: i128,
}

// ── Contract ──────────────────────────────────────────────────────────────────
/// Lifetime sums for detailed grant records already archived.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchivedTotals {
    pub grant_count: u64,
    pub granted: i128,
    pub claimed: i128,
    pub revoked: i128,
}

impl ArchivedTotals {
    fn zero() -> Self {
        Self {
            grant_count: 0,
            granted: 0,
            claimed: 0,
            revoked: 0,
        }
    }
}

#[contract]
pub struct FlowRewards;

// ── Storage helpers ───────────────────────────────────────────────────────────

fn balances(env: &Env, key: &DataKey) -> Map<(Address, Address), i128> {
    env.storage()
        .instance()
        .get(key)
        .unwrap_or_else(|| Map::new(env))
}

fn treasury(env: &Env) -> Map<Address, i128> {
    env.storage()
        .instance()
        .get(&DataKey::Treasury)
        .unwrap_or_else(|| Map::new(env))
}

/// Append `grant_id` to the per-recipient index used by `reward_history`.
fn push_recipient_index(env: &Env, recipient: &Address, grant_id: u64) {
    let key = DataKey::RecipientIndex(recipient.clone());
    let mut index: Vec<u64> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| Vec::new(env));
    index.push_back(grant_id);
    env.storage().persistent().set(&key, &index);
    extend_history_ttl(env, &key);
}

fn grant_ids(env: &Env) -> Vec<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::GrantIds)
        .unwrap_or_else(|| Vec::new(env))
}

fn extend_history_ttl(env: &Env, key: &DataKey) {
    env.storage().persistent().extend_ttl(
        key,
        HISTORY_TTL_THRESHOLD,
        HISTORY_TTL_EXTEND_TO,
    );
}

fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_TTL_THRESHOLD, INSTANCE_TTL_EXTEND_TO);
}

fn add_to_archived_totals(
    env: &Env,
    record: &GrantRecord,
) -> Result<(), Error> {
    let mut totals: Map<(Address, Address), ArchivedTotals> = env
        .storage()
        .instance()
        .get(&DataKey::ArchivedTotals)
        .unwrap_or_else(|| Map::new(env));
    let key = (record.recipient.clone(), record.asset.clone());
    let mut value = totals.get(key.clone()).unwrap_or_else(ArchivedTotals::zero);
    value.grant_count = value
        .grant_count
        .checked_add(1)
        .ok_or(Error::ArithmeticOverflow)?;
    value.granted = value
        .granted
        .checked_add(record.amount)
        .ok_or(Error::ArithmeticOverflow)?;
    value.claimed = value
        .claimed
        .checked_add(record.claimed)
        .ok_or(Error::ArithmeticOverflow)?;
    value.revoked = value
        .revoked
        .checked_add(record.revoked)
        .ok_or(Error::ArithmeticOverflow)?;
    totals.set(key, value);
    env.storage()
        .instance()
        .set(&DataKey::ArchivedTotals, &totals);
    Ok(())
}

fn archive_settled(env: &Env, limit: u32) -> Result<u32, Error> {
    let ids = grant_ids(env);
    let first_new_id: Option<u64> = env.storage().instance().get(&DataKey::FirstGrantId);
    let mut retained = Vec::new(env);
    let mut archived = 0;

    for grant_id in ids.iter() {
        let key = DataKey::GrantRecord(grant_id);
        let record: Option<GrantRecord> = env.storage().persistent().get(&key);
        match record {
            Some(record)
                if archived < limit
                    && record.claimed + record.revoked == record.amount =>
            {
                add_to_archived_totals(env, &record)?;
                env.storage().persistent().remove(&key);
                if first_new_id.is_some_and(|first| grant_id >= first) {
                    env.storage()
                        .persistent()
                        .remove(&DataKey::GrantId(grant_id));
                }
                archived += 1;
            }
            Some(_) => retained.push_back(grant_id),
            None => {
                if first_new_id.is_some_and(|first| grant_id >= first) {
                    env.storage()
                        .persistent()
                        .remove(&DataKey::GrantId(grant_id));
                }
            }
        }
    }

    env.storage()
        .persistent()
        .set(&DataKey::GrantIds, &retained);
    extend_history_ttl(env, &DataKey::GrantIds);
    Ok(archived)
}

#[contractimpl]
impl FlowRewards {
    // ── Treasury ──────────────────────────────────────────────────────────────

    /// Add funds to the treasury for `asset`.
    pub fn fund_treasury(
        env: Env,
        admin: Address,
        asset: Address,
        amount: i128,
    ) -> Result<(), Error> {
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);

        let mut funds = treasury(&env);
        let current = funds.get(asset.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset, updated);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        Ok(())
    }

    // ── Grants ────────────────────────────────────────────────────────────────

    /// Record a reward grant to a verified participant.
    ///
    /// The grant is appended to the per-recipient index so it is reachable via
    /// `reward_history`.
    /// The first grant ID may be any value; subsequent IDs must increase by
    /// exactly one. This compact sequence watermark prevents replay after an
    /// individual ID marker has been removed during archival.
    pub fn grant(
        env: Env,
        admin: Address,
        recipient: Address,
        asset: Address,
        role: Symbol,
        amount: i128,
        grant_id: u64,
    ) -> Result<(), Error> {
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        if !Self::is_supported_role(&role) {
            return Err(Error::UnsupportedRole);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);
        Self::apply_grant(&env, recipient, asset, amount, grant_id)
    }

    /// Record up to `MAX_BATCH` grants in one call. Each entry is
    /// `(recipient, role, asset, amount, grant_id)` and goes through the same
    /// checks as `grant`. Any failing entry aborts the whole call, so no
    /// partial batch is ever recorded.
    pub fn grant_batch(
        env: Env,
        admin: Address,
        entries: Vec<(Address, Symbol, Address, i128, u64)>,
    ) -> Result<(), Error> {
        if entries.is_empty() || entries.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);

        for (recipient, role, asset, amount, grant_id) in entries.iter() {
            if amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            if !Self::is_supported_role(&role) {
                return Err(Error::UnsupportedRole);
            }
            Self::apply_grant(&env, recipient, asset, amount, grant_id)?;
        }
        Ok(())
    }

    /// Pause new reward grants. Existing balances and totals are unchanged.
    pub fn pause_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &true);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, true),
        );
        Ok(())
    }

    /// Resume reward grants. Pausing has no effect on lifetime totals.
    pub fn resume_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &false);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, false),
        );
        Ok(())
    }

    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::pause_grants(env, admin)
    }

    pub fn resume(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn grants_paused(env: Env) -> bool {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Paused).unwrap_or(false)
    }

    pub fn is_paused(env: Env) -> bool {
        Self::grants_paused(env)
    }

    pub fn set_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        if old.is_some() { return Err(Error::Unauthorized); }
        new_admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("admin"), symbol_short!("changed")),
            (old, new_admin),
        );
        Ok(())
    }

    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingAdmin, &new_admin);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        new_admin.require_auth();
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        match pending {
            Some(pending) if pending == new_admin => {
                let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
                env.storage().instance().set(&DataKey::Admin, &new_admin);
                env.storage().instance().remove(&DataKey::PendingAdmin);
                extend_instance_ttl(&env);
                env.events().publish(
                    (symbol_short!("admin"), symbol_short!("changed")),
                    (old, new_admin),
                );
                Ok(())
            }
            _ => Err(Error::Unauthorized),
        }
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    pub fn admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Admin)
    }

    pub fn archive_history(env: Env, limit: u32) -> Result<u32, Error> {
        if limit == 0 || limit > MAX_ARCHIVE_BATCH { return Err(Error::InvalidArchiveLimit); }
        extend_instance_ttl(&env);
        let mut ids = grant_ids(&env);
        let mut retained = Vec::new(&env);
        let mut archived = 0u32;

        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            match env.storage().persistent().get::<_, GrantRecord>(&key) {
                Some(record) if archived < limit && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount => {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(&env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    archived += 1;
                }
                Some(_) => retained.push_back(grant_id),
                None => {}
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(&env, &DataKey::GrantIds);
        Ok(archived)
    }

    pub fn claim(env: Env, recipient: Address, asset: Address, amount: i128) -> Result<(), Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        recipient.require_auth();
        extend_instance_ttl(&env);
        if amount > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
            return Err(Error::InsufficientClaimable);
        }

        let mut remaining = amount;
        let index_key = DataKey::RecipientIndex(recipient.clone());
        let ids: Vec<u64> = env.storage().persistent().get(&index_key).unwrap_or_else(|| Vec::new(&env));
        for grant_id in ids.iter() {
            if remaining == 0 { break; }
            let key = DataKey::GrantRecord(grant_id);
            let mut record: GrantRecord = match env.storage().persistent().get(&key) { Some(r) => r, None => continue };
            if record.recipient != recipient || record.asset != asset { continue; }
            if let Some(expires_at) = env.storage().persistent().get::<_, u64>(&DataKey::GrantExpiry(grant_id)) {
                if env.ledger().timestamp() >= expires_at { continue; }
            }
            let unclaimed = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).unwrap_or(0);
            if unclaimed <= 0 { continue; }
            let take = remaining.min(unclaimed);
            record.claimed = record.claimed.checked_add(take).ok_or(Error::ArithmeticOverflow)?;
            remaining = remaining.checked_sub(take).ok_or(Error::ArithmeticOverflow)?;
            env.storage().persistent().set(&key, &record);
            extend_history_ttl(&env, &key);
        }

        let mut claimed = balances(&env, &DataKey::Claimed);
        let balance_key = (recipient, asset);
        let current = claimed.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        claimed.set(balance_key, updated);
        env.storage().instance().set(&DataKey::Claimed, &claimed);
        Ok(())
    }

    pub fn claim_batch(
        env: Env,
        recipient: Address,
        claims: Vec<(Address, i128)>,
    ) -> Result<(), Error> {
        if claims.is_empty() || claims.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        recipient.require_auth();
        extend_instance_ttl(&env);

        let mut seen: Map<Address, bool> = Map::new(&env);
        let mut total_by_asset: Map<Address, i128> = Map::new(&env);
        for (asset, amount) in claims.iter() {
            if amount <= 0 { return Err(Error::InvalidAmount); }
            if seen.get(asset.clone()).unwrap_or(false) { return Err(Error::DuplicateGrant); }
            seen.set(asset.clone(), true);
            let current = total_by_asset.get(asset.clone()).unwrap_or(0);
            let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
            if updated > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
                return Err(Error::InsufficientClaimable);
            }
            total_by_asset.set(asset, updated);
        }

        for (asset, amount) in claims.iter() {
            Self::claim(env.clone(), recipient.clone(), asset, amount)?;
        }
        Ok(())
    }

    pub fn claimable_by_asset(env: Env, recipient: Address) -> Vec<(Address, i128)> {
        extend_instance_ttl(&env);
        let granted = balances(&env, &DataKey::Granted);
        let mut out = Vec::new(&env);
        let keys = granted.keys();
        let mut i: u32 = 0;
        let total = keys.len();
        while i < total {
            let key = keys.get(i).unwrap();
            if key.0 == recipient {
                let amount = Self::claimable(env.clone(), recipient.clone(), key.1.clone());
                if amount > 0 {
                    out.push_back((key.1.clone(), amount));
                }
            }
            i += 1;
        }
        out
    }

    pub fn revoke(env: Env, admin: Address, grant_id: u64) -> Result<i128, Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        extend_history_ttl(&env, &key);
        Ok(reclaimable)
    }

    pub fn total_granted(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Granted).get((recipient, asset)).unwrap_or(0)
    }

    pub fn total_claimed(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0)
    }

    pub fn claimable(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        let granted = balances(&env, &DataKey::Granted).get((recipient.clone(), asset.clone())).unwrap_or(0);
        let claimed = balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0);
        granted.checked_sub(claimed).unwrap_or(0)
    }

    pub fn treasury_balance(env: Env, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        treasury(&env).get(asset).unwrap_or(0)
    }

    pub fn is_grant_processed(env: Env, grant_id: u64) -> bool {
        extend_instance_ttl(&env);
        if env.storage().persistent().has(&DataKey::GrantId(grant_id)) { return true; }
        let first: Option<u64> = env.storage().instance().get(&DataKey::FirstGrantId);
        let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
        matches!((first, last), (Some(first), Some(last)) if grant_id >= first && grant_id <= last)
    }

    pub fn archived_totals(env: Env, recipient: Address, asset: Address) -> ArchivedTotals {
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .get::<_, Map<(Address, Address), ArchivedTotals>>(&DataKey::ArchivedTotals)
            .and_then(|totals| totals.get((recipient, asset)))
            .unwrap_or_else(ArchivedTotals::zero)
    }

    pub fn archived_totals_page(
        env: Env,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<((Address, Address), ArchivedTotals)>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE {
            return Err(Error::InvalidPageSize);
        }
        extend_instance_ttl(&env);
        let totals: Map<(Address, Address), ArchivedTotals> = env
            .storage()
            .instance()
            .get(&DataKey::ArchivedTotals)
            .unwrap_or_else(|| Map::new(&env));
        let keys = totals.keys();
        let total = keys.len();
        let mut page = Vec::new(&env);
        if offset >= total {
            return Ok(page);
        }
        let end = (offset + limit).min(total);
        let mut i = offset;
        while i < end {
            let key = keys.get(i).unwrap();
            if let Some(value) = totals.get(key.clone()) {
                page.push_back((key, value));
            }
            i += 1;
        }
        Ok(page)
    }

    pub fn set_grant_expiry(
        env: Env,
        admin: Address,
        grant_id: u64,
        expires_at: u64,
    ) -> Result<(), Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        if expires_at == 0 { return Err(Error::InvalidExpiry); }
        let key = DataKey::GrantRecord(grant_id);
        let _record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        env.storage().persistent().set(&DataKey::GrantExpiry(grant_id), &expires_at);
        extend_history_ttl(&env, &DataKey::GrantExpiry(grant_id));
        Ok(())
    }

    pub fn grant_expiry(env: Env, grant_id: u64) -> Option<u64> {
        env.storage().persistent().get(&DataKey::GrantExpiry(grant_id))
    }

    pub fn expire_grant(env: Env, grant_id: u64) -> Result<i128, Error> {
        extend_instance_ttl(&env);
        let expires_at: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::GrantExpiry(grant_id))
            .ok_or(Error::InvalidExpiry)?;
        let now = env.ledger().timestamp();
        if now < expires_at { return Err(Error::InvalidExpiry); }
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let role_totals = match env.storage().persistent().get::<_, Symbol>(&DataKey::GrantRole(grant_id)) {
            Some(role) => {
                let mut by_role = role_balances(&env);
                let role_key = (record.recipient.clone(), role, record.asset.clone());
                let role_current = by_role.get(role_key.clone()).unwrap_or(0);
                let role_updated = role_current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
                by_role.set(role_key, role_updated);
                Some(by_role)
            }
            None => None,
        };

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        let mut reasons: Vec<(u32, i128)> = env
            .storage()
            .persistent()
            .get(&DataKey::RevocationReasons(grant_id))
            .unwrap_or_else(|| Vec::new(&env));
        reasons.push_back((REVOCATION_REASON_ADMINISTRATIVE_CORRECTION, reclaimable));

        env.storage().instance().set(&DataKey::Granted, &granted);
        if let Some(by_role) = role_totals {
            env.storage().instance().set(&DataKey::GrantedByRole, &by_role);
        }
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        env.storage().persistent().set(&DataKey::RevocationReasons(grant_id), &reasons);
        env.storage().persistent().remove(&DataKey::GrantExpiry(grant_id));
        extend_history_ttl(&env, &key);
        extend_history_ttl(&env, &DataKey::RevocationReasons(grant_id));
        Ok(reclaimable)
    }

    pub fn revoked_amount(env: Env, grant_id: u64) -> i128 {
        let record: Option<GrantRecord> = env.storage().persistent().get(&DataKey::GrantRecord(grant_id));
        record.map(|r| r.revoked).unwrap_or(0)
    }

    pub fn reward_history(env: Env, recipient: Address, offset: u32, limit: u32) -> Result<Vec<GrantRecord>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE { return Err(Error::InvalidPageSize); }
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        let total = ids.len();
        let mut page = Vec::new(&env);
        if offset >= total { return Ok(page); }
        let end = (offset + limit).min(total);
        for i in offset..end {
            let grant_id = ids.get(i).unwrap();
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&DataKey::GrantRecord(grant_id)) {
                page.push_back(record);
            }
        }
        Ok(page)
    }

    pub fn grant_count(env: Env, recipient: Address) -> u32 {
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        ids.len()
    }

    fn require_active_admin(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin == *caller => Ok(()), _ => Err(Error::Unauthorized) }
    }

    fn require_admin_if_configured(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin != *caller => Err(Error::Unauthorized), _ => Ok(()) }
    }

    fn require_grants_not_paused(env: &Env) -> Result<(), Error> {
        let paused: bool = env.storage().instance().get(&DataKey::Paused).unwrap_or(false);
        if paused { Err(Error::GrantsPaused) } else { Ok(()) }
    }

    fn is_supported_role(role: &Symbol) -> bool {
        *role == ROLE_SUBMITTER || *role == ROLE_VERIFIER
    }

    fn apply_grant(env: &Env, recipient: Address, asset: Address, amount: i128, grant_id: u64) -> Result<(), Error> {
        if Self::is_grant_processed(env.clone(), grant_id) { return Err(Error::DuplicateGrant); }

        let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
        let (first_id, last_id) = match last {
            Some(last) => {
                let next = last.checked_add(1).ok_or(Error::GrantIdNotSequential)?;
                if grant_id != next { return Err(Error::GrantIdNotSequential); }
                let first = env.storage().instance().get(&DataKey::FirstGrantId).unwrap_or(grant_id);
                (first, grant_id)
            }
            None => (grant_id, grant_id),
        };

        let mut ids = grant_ids(env);
        if ids.len() >= MAX_GRANT_HISTORY {
            Self::archive_settled_one(env, &mut ids)?;
            if ids.len() >= MAX_GRANT_HISTORY { return Err(Error::HistoryFull); }
        }

        let mut funds = treasury(env);
        let available = funds.get(asset.clone()).unwrap_or(0);
        if amount > available { return Err(Error::InsufficientTreasury); }

        let mut granted = balances(env, &DataKey::Granted);
        let balance_key = (recipient.clone(), asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let updated_funds = available.checked_sub(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset.clone(), updated_funds);

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().instance().set(&DataKey::FirstGrantId, &first_id);
        env.storage().instance().set(&DataKey::LastGrantId, &last_id);

        let record_key = DataKey::GrantRecord(grant_id);
        env.storage().persistent().set(&record_key, &GrantRecord {
            recipient: recipient.clone(), asset, amount, claimed: 0, revoked: 0,
        });
        env.storage().persistent().set(&DataKey::GrantId(grant_id), &true);
        extend_history_ttl(env, &record_key);
        extend_history_ttl(env, &DataKey::GrantId(grant_id));
        push_recipient_index(env, &recipient, grant_id);

        ids.push_back(grant_id);
        env.storage().persistent().set(&DataKey::GrantIds, &ids);
        extend_history_ttl(env, &DataKey::GrantIds);
        Ok(())
    }

    fn archive_settled_one(env: &Env, ids: &mut Vec<u64>) -> Result<(), Error> {
        let mut retained = Vec::new(env);
        let mut archived = false;
        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&key) {
                if !archived && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    archived = true;
                } else {
                    retained.push_back(grant_id);
                }
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(env, &DataKey::GrantIds);
        *ids = retained;
        Ok(())
    }
}

/*
#![no_std]
//! `FlowRewards` releases rewards to verified submitters and verifiers.
//!
//! # Paginated reward history (CT-10)
//!
//!
//! # Paginated reward history (CT-10)
//!
//! Every call to `grant` appends the grant ID to a per-recipient index stored
//! in persistent storage under `DataKey::RecipientIndex(recipient)`. The index
//! is an append-only `Vec<u64>` so offset-based cursors are stable: a new grant
//! appended after a page was handed to a caller never shifts earlier entries,
//! so the caller can page forward without seeing duplicates or skips.
//!
//! `reward_history(recipient, offset, limit)` returns a bounded, deterministic
//! page of `GrantRecord`s:
//!
//! * `limit` must be `1..=MAX_HISTORY_PAGE_SIZE`; anything else returns
//!   `Error::InvalidPageSize`.
//! * `offset` is the zero-based position in the per-recipient index to start
//!   from. An offset past the end returns an empty `Vec`.
//! * The returned `Vec` contains at most `limit` entries.

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, Env, Map, Symbol,
    Vec,
};

// ── Constants ────────────────────────────────────────────────────────────────

/// Supported reward roles.
pub const ROLE_SUBMITTER: Symbol = symbol_short!("submitter");
pub const ROLE_VERIFIER: Symbol = symbol_short!("verifier");

/// Maximum number of grants accepted by one `grant_batch` call.
pub const MAX_BATCH: u32 = 20;
/// Maximum number of per-grant records retained at a time.
pub const MAX_GRANT_HISTORY: u32 = 100;
/// Maximum records that one archival call may process.
pub const MAX_ARCHIVE_BATCH: u32 = 20;

const HISTORY_TTL_THRESHOLD: u32 = 100;
const HISTORY_TTL_EXTEND_TO: u32 = 500_000;
const INSTANCE_TTL_THRESHOLD: u32 = 100;
const INSTANCE_TTL_EXTEND_TO: u32 = 500_000;


/// Supported reward roles.
pub const ROLE_SUBMITTER: Symbol = symbol_short!("submitter");
pub const ROLE_VERIFIER: Symbol = symbol_short!("verifier");

/// Maximum number of grants accepted by one `grant_batch` call.
pub const MAX_BATCH: u32 = 20;
/// Maximum number of per-grant records retained at a time.
pub const MAX_GRANT_HISTORY: u32 = 100;
/// Maximum records that one archival call may process.
pub const MAX_ARCHIVE_BATCH: u32 = 20;

const HISTORY_TTL_THRESHOLD: u32 = 100;
const HISTORY_TTL_EXTEND_TO: u32 = 500_000;
const INSTANCE_TTL_THRESHOLD: u32 = 100;
const INSTANCE_TTL_EXTEND_TO: u32 = 500_000;

/// Maximum entries returned by one `reward_history` page.
pub const MAX_HISTORY_PAGE_SIZE: u32 = 50;

// ── Errors ───────────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    /// `amount` is zero or negative.
    InvalidAmount = 1,
    /// The role is not `submitter` or `verifier`.
    UnsupportedRole = 2,
    /// A grant with this ID was already processed.
    DuplicateGrant = 3,
    /// The recipient has nothing to claim.
    NothingToClaim = 4,
    /// The grant exceeds the treasury funds available for the asset.
    InsufficientTreasury = 5,
    /// The claim exceeds the recipient's claimable balance.
    InsufficientClaimable = 6,
    /// A grant batch is empty or larger than `MAX_BATCH`.
    InvalidBatchSize = 7,
    /// The grant ID was not found in storage.
    GrantNotFound = 8,
    /// The grant was already fully claimed.
    GrantAlreadyClaimed = 9,
    /// The grant was already fully revoked.
    GrantAlreadyRevoked = 10,
    /// A bounded page size was zero or above `MAX_HISTORY_PAGE_SIZE`.
    InvalidPageSize = 11,
    InsufficientTreasury = 5,
    InsufficientClaimable = 6,
    GrantNotFound = 7,
    GrantAlreadyClaimed = 8,
    GrantAlreadyRevoked = 9,
    HistoryFull = 10,
    GrantIdNotSequential = 11,
    InvalidArchiveLimit = 12,
    ArithmeticOverflow = 13,
    InvalidBatchSize = 14,
    /// A grant batch is empty or larger than `MAX_BATCH`.
    InvalidBatchSize = 10,
    /// The caller is not authorized to perform the admin operation.
    Unauthorized = 11,
}

// ── Storage keys ─────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    /// `Map<(Address, Address), i128>` — total granted per (recipient, asset).
    Granted,
    /// `Map<(Address, Address), i128>` — total claimed per (recipient, asset).
    Claimed,
    /// `Map<Address, i128>` — treasury funds per asset.
    Treasury,
    /// `bool` sentinel — marks a grant ID as processed (deduplication).
    GrantId(u64),
    /// `GrantRecord` — full record for a single grant.
    GrantRecord(u64),
    /// The current rewards admin.
    Admin,
    /// `Vec<u64>` — per-recipient append-only grant-ID index (CT-10).
    RecipientIndex(Address),
    GrantIds,
    FirstGrantId,
    LastGrantId,
    LegacyMaxGrantId,
    ArchivedTotals,
    Admin,
    /// The current rewards admin.
    Admin,
    /// The proposed rewards admin awaiting acceptance.
    PendingAdmin,
}

// ── Types ─────────────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GrantRecord {
    pub recipient: Address,
    pub asset: Address,
    pub amount: i128,
    pub claimed: i128,
    pub revoked: i128,
}

// ── Contract ──────────────────────────────────────────────────────────────────
/// Lifetime sums for detailed grant records already archived.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArchivedTotals {
    pub grant_count: u64,
    pub granted: i128,
    pub claimed: i128,
    pub revoked: i128,
}

impl ArchivedTotals {
    fn zero() -> Self {
        Self {
            grant_count: 0,
            granted: 0,
            claimed: 0,
            revoked: 0,
        }
    }
}

#[contract]
pub struct FlowRewards;

// ── Storage helpers ───────────────────────────────────────────────────────────

fn balances(env: &Env, key: &DataKey) -> Map<(Address, Address), i128> {
    env.storage()
        .instance()
        .get(key)
        .unwrap_or_else(|| Map::new(env))
}

fn treasury(env: &Env) -> Map<Address, i128> {
    env.storage()
        .instance()
        .get(&DataKey::Treasury)
        .unwrap_or_else(|| Map::new(env))
}

/// Append `grant_id` to the per-recipient index used by `reward_history`.
fn push_recipient_index(env: &Env, recipient: &Address, grant_id: u64) {
    let key = DataKey::RecipientIndex(recipient.clone());
    let mut index: Vec<u64> = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| Vec::new(env));
    index.push_back(grant_id);
    env.storage().persistent().set(&key, &index);
    extend_history_ttl(env, &key);
}

fn grant_ids(env: &Env) -> Vec<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::GrantIds)
        .unwrap_or_else(|| Vec::new(env))
}

fn extend_history_ttl(env: &Env, key: &DataKey) {
    env.storage().persistent().extend_ttl(
        key,
        HISTORY_TTL_THRESHOLD,
        HISTORY_TTL_EXTEND_TO,
    );
}

fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_TTL_THRESHOLD, INSTANCE_TTL_EXTEND_TO);
}

fn add_to_archived_totals(
    env: &Env,
    record: &GrantRecord,
) -> Result<(), Error> {
    let mut totals: Map<(Address, Address), ArchivedTotals> = env
        .storage()
        .instance()
        .get(&DataKey::ArchivedTotals)
        .unwrap_or_else(|| Map::new(env));
    let key = (record.recipient.clone(), record.asset.clone());
    let mut value = totals.get(key.clone()).unwrap_or_else(ArchivedTotals::zero);
    value.grant_count = value
        .grant_count
        .checked_add(1)
        .ok_or(Error::ArithmeticOverflow)?;
    value.granted = value
        .granted
        .checked_add(record.amount)
        .ok_or(Error::ArithmeticOverflow)?;
    value.claimed = value
        .claimed
        .checked_add(record.claimed)
        .ok_or(Error::ArithmeticOverflow)?;
    value.revoked = value
        .revoked
        .checked_add(record.revoked)
        .ok_or(Error::ArithmeticOverflow)?;
    totals.set(key, value);
    env.storage()
        .instance()
        .set(&DataKey::ArchivedTotals, &totals);
    Ok(())
}

fn archive_settled(env: &Env, limit: u32) -> Result<u32, Error> {
    let ids = grant_ids(env);
    let first_new_id: Option<u64> = env.storage().instance().get(&DataKey::FirstGrantId);
    let mut retained = Vec::new(env);
    let mut archived = 0;

    for grant_id in ids.iter() {
        let key = DataKey::GrantRecord(grant_id);
        let record: Option<GrantRecord> = env.storage().persistent().get(&key);
        match record {
            Some(record)
                if archived < limit
                    && record.claimed + record.revoked == record.amount =>
            {
                add_to_archived_totals(env, &record)?;
                env.storage().persistent().remove(&key);
                if first_new_id.is_some_and(|first| grant_id >= first) {
                    env.storage()
                        .persistent()
                        .remove(&DataKey::GrantId(grant_id));
                }
                archived += 1;
            }
            Some(_) => retained.push_back(grant_id),
            None => {
                if first_new_id.is_some_and(|first| grant_id >= first) {
                    env.storage()
                        .persistent()
                        .remove(&DataKey::GrantId(grant_id));
                }
            }
        }
    }

    env.storage()
        .persistent()
        .set(&DataKey::GrantIds, &retained);
    extend_history_ttl(env, &DataKey::GrantIds);
    Ok(archived)
}

#[contractimpl]
impl FlowRewards {
    // ── Treasury ──────────────────────────────────────────────────────────────

    /// Add funds to the treasury for `asset`.
    pub fn fund_treasury(
        env: Env,
        admin: Address,
        asset: Address,
        amount: i128,
    ) -> Result<(), Error> {
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);

        let mut funds = treasury(&env);
        let current = funds.get(asset.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset, updated);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        Ok(())
    }

    // ── Grants ────────────────────────────────────────────────────────────────

    /// Record a reward grant to a verified participant.
    ///
    /// The grant is appended to the per-recipient index so it is reachable via
    /// `reward_history`.
    /// The first grant ID may be any value; subsequent IDs must increase by
    /// exactly one. This compact sequence watermark prevents replay after an
    /// individual ID marker has been removed during archival.
    pub fn grant(
        env: Env,
        admin: Address,
        recipient: Address,
        asset: Address,
        role: Symbol,
        amount: i128,
        grant_id: u64,
    ) -> Result<(), Error> {
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        if !Self::is_supported_role(&role) {
            return Err(Error::UnsupportedRole);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);
        Self::apply_grant(&env, recipient, asset, amount, grant_id)
    }

    /// Record up to `MAX_BATCH` grants in one call. Each entry is
    /// `(recipient, role, asset, amount, grant_id)` and goes through the same
    /// checks as `grant`. Any failing entry aborts the whole call, so no
    /// partial batch is ever recorded.
    pub fn grant_batch(
        env: Env,
        admin: Address,
        entries: Vec<(Address, Symbol, Address, i128, u64)>,
    ) -> Result<(), Error> {
        if entries.is_empty() || entries.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);

        for (recipient, role, asset, amount, grant_id) in entries.iter() {
            if amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            if !Self::is_supported_role(&role) {
                return Err(Error::UnsupportedRole);
            }
            Self::apply_grant(&env, recipient, asset, amount, grant_id)?;
        }
        Ok(())
    }

    /// Pause new reward grants. Existing balances and totals are unchanged.
    pub fn pause_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &true);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, true),
        );
        Ok(())
    }

    /// Resume reward grants. Pausing has no effect on lifetime totals.
    pub fn resume_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &false);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, false),
        );
        Ok(())
    }

    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::pause_grants(env, admin)
    }

    pub fn resume(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn grants_paused(env: Env) -> bool {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Paused).unwrap_or(false)
    }

    pub fn is_paused(env: Env) -> bool {
        Self::grants_paused(env)
    }

    pub fn set_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        if old.is_some() { return Err(Error::Unauthorized); }
        new_admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("admin"), symbol_short!("changed")),
            (old, new_admin),
        );
        Ok(())
    }

    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingAdmin, &new_admin);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        new_admin.require_auth();
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        match pending {
            Some(pending) if pending == new_admin => {
                let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
                env.storage().instance().set(&DataKey::Admin, &new_admin);
                env.storage().instance().remove(&DataKey::PendingAdmin);
                extend_instance_ttl(&env);
                env.events().publish(
                    (symbol_short!("admin"), symbol_short!("changed")),
                    (old, new_admin),
                );
                Ok(())
            }
            _ => Err(Error::Unauthorized),
        }
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    pub fn admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Admin)
    }

    pub fn archive_history(env: Env, limit: u32) -> Result<u32, Error> {
        if limit == 0 || limit > MAX_ARCHIVE_BATCH { return Err(Error::InvalidArchiveLimit); }
        extend_instance_ttl(&env);
        let mut ids = grant_ids(&env);
        let mut retained = Vec::new(&env);
        let mut archived = 0u32;

        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            match env.storage().persistent().get::<_, GrantRecord>(&key) {
                Some(record) if archived < limit && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount => {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(&env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    archived += 1;
                }
                Some(_) => retained.push_back(grant_id),
                None => {}
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(&env, &DataKey::GrantIds);
        Ok(archived)
    }

    pub fn claim(env: Env, recipient: Address, asset: Address, amount: i128) -> Result<(), Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        recipient.require_auth();
        extend_instance_ttl(&env);
        if amount > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
            return Err(Error::InsufficientClaimable);
        }

        let mut remaining = amount;
        let index_key = DataKey::RecipientIndex(recipient.clone());
        let ids: Vec<u64> = env.storage().persistent().get(&index_key).unwrap_or_else(|| Vec::new(&env));
        for grant_id in ids.iter() {
            if remaining == 0 { break; }
            let key = DataKey::GrantRecord(grant_id);
            let mut record: GrantRecord = match env.storage().persistent().get(&key) { Some(r) => r, None => continue };
            if record.recipient != recipient || record.asset != asset { continue; }
            let unclaimed = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).unwrap_or(0);
            if unclaimed <= 0 { continue; }
            let take = remaining.min(unclaimed);
            record.claimed = record.claimed.checked_add(take).ok_or(Error::ArithmeticOverflow)?;
            remaining = remaining.checked_sub(take).ok_or(Error::ArithmeticOverflow)?;
            env.storage().persistent().set(&key, &record);
            extend_history_ttl(&env, &key);
        }

        let mut claimed = balances(&env, &DataKey::Claimed);
        let balance_key = (recipient, asset);
        let current = claimed.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        claimed.set(balance_key, updated);
        env.storage().instance().set(&DataKey::Claimed, &claimed);
        Ok(())
    }

    pub fn claim_batch(
        env: Env,
        recipient: Address,
        claims: Vec<(Address, i128)>,
    ) -> Result<(), Error> {
        if claims.is_empty() || claims.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        recipient.require_auth();
        extend_instance_ttl(&env);

        let mut seen: Map<Address, bool> = Map::new(&env);
        let mut total_by_asset: Map<Address, i128> = Map::new(&env);
        for (asset, amount) in claims.iter() {
            if amount <= 0 { return Err(Error::InvalidAmount); }
            if seen.get(asset.clone()).unwrap_or(false) { return Err(Error::DuplicateGrant); }
            seen.set(asset.clone(), true);
            let current = total_by_asset.get(asset.clone()).unwrap_or(0);
            let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
            if updated > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
                return Err(Error::InsufficientClaimable);
            }
            total_by_asset.set(asset, updated);
        }

        for (asset, amount) in claims.iter() {
            Self::claim(env.clone(), recipient.clone(), asset, amount)?;
        }
        Ok(())
    }

    pub fn claimable_by_asset(env: Env, recipient: Address) -> Vec<(Address, i128)> {
        extend_instance_ttl(&env);
        let granted = balances(&env, &DataKey::Granted);
        let mut out = Vec::new(&env);
        let keys = granted.keys();
        let mut i: u32 = 0;
        let total = keys.len();
        while i < total {
            let key = keys.get(i).unwrap();
            if key.0 == recipient {
                let amount = Self::claimable(env.clone(), recipient.clone(), key.1.clone());
                if amount > 0 {
                    out.push_back((key.1.clone(), amount));
                }
            }
            i += 1;
        }
        out
    }

    pub fn revoke(env: Env, admin: Address, grant_id: u64) -> Result<i128, Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        extend_history_ttl(&env, &key);
        Ok(reclaimable)
    }

    pub fn total_granted(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Granted).get((recipient, asset)).unwrap_or(0)
    }

    pub fn total_claimed(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0)
    }

        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);
        Self::apply_grant(&env, recipient, asset, amount, grant_id)
    }

    /// Record up to `MAX_BATCH` grants in one call. Each entry is
    /// `(recipient, role, asset, amount, grant_id)` and goes through the same
    /// checks as `grant`. Any failing entry aborts the whole call, so no
    /// partial batch is ever recorded.
    pub fn grant_batch(
        env: Env,
        admin: Address,
        entries: Vec<(Address, Symbol, Address, i128, u64)>,
    ) -> Result<(), Error> {
        if entries.is_empty() || entries.len() > MAX_BATCH {
            return Err(Error::InvalidBatchSize);
        }
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        Self::require_grants_not_paused(&env)?;
        extend_instance_ttl(&env);

        for (recipient, role, asset, amount, grant_id) in entries.iter() {
            if amount <= 0 {
                return Err(Error::InvalidAmount);
            }
            if !Self::is_supported_role(&role) {
                return Err(Error::UnsupportedRole);
            }
            Self::apply_grant(&env, recipient, asset, amount, grant_id)?;
        }
        Ok(())
    }

    /// Pause new reward grants. Existing balances and totals are unchanged.
    pub fn pause_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &true);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, true),
        );
        Ok(())
    }

    /// Resume reward grants. Pausing has no effect on lifetime totals.
    pub fn resume_grants(env: Env, admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Paused, &false);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("grants"), symbol_short!("paused")),
            (admin, false),
        );
        Ok(())
    }

    pub fn pause(env: Env, admin: Address) -> Result<(), Error> {
        Self::pause_grants(env, admin)
    }

    pub fn resume(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn unpause(env: Env, admin: Address) -> Result<(), Error> {
        Self::resume_grants(env, admin)
    }

    pub fn grants_paused(env: Env) -> bool {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Paused).unwrap_or(false)
    }

    pub fn is_paused(env: Env) -> bool {
        Self::grants_paused(env)
    }

    pub fn set_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        if old.is_some() { return Err(Error::Unauthorized); }
        new_admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        extend_instance_ttl(&env);
        env.events().publish(
            (symbol_short!("admin"), symbol_short!("changed")),
            (old, new_admin),
        );
        Ok(())
    }

    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), Error> {
        admin.require_auth();
        Self::require_active_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::PendingAdmin, &new_admin);
        extend_instance_ttl(&env);
        Ok(())
    }

    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), Error> {
        new_admin.require_auth();
        let pending: Option<Address> = env.storage().instance().get(&DataKey::PendingAdmin);
        match pending {
            Some(pending) if pending == new_admin => {
                let old: Option<Address> = env.storage().instance().get(&DataKey::Admin);
                env.storage().instance().set(&DataKey::Admin, &new_admin);
                env.storage().instance().remove(&DataKey::PendingAdmin);
                extend_instance_ttl(&env);
                env.events().publish(
                    (symbol_short!("admin"), symbol_short!("changed")),
                    (old, new_admin),
                );
                Ok(())
            }
            _ => Err(Error::Unauthorized),
        }
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    pub fn admin(env: Env) -> Option<Address> {
        extend_instance_ttl(&env);
        env.storage().instance().get(&DataKey::Admin)
    }

    pub fn archive_history(env: Env, limit: u32) -> Result<u32, Error> {
        if limit == 0 || limit > MAX_ARCHIVE_BATCH { return Err(Error::InvalidArchiveLimit); }
        extend_instance_ttl(&env);
        let mut ids = grant_ids(&env);
        let mut retained = Vec::new(&env);
        let mut archived = 0u32;

        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            match env.storage().persistent().get::<_, GrantRecord>(&key) {
                Some(record) if archived < limit && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount => {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(&env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    archived += 1;
                }
                Some(_) => retained.push_back(grant_id),
                None => {}
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(&env, &DataKey::GrantIds);
        Ok(archived)
    }

    pub fn claim(env: Env, recipient: Address, asset: Address, amount: i128) -> Result<(), Error> {
        if amount <= 0 { return Err(Error::InvalidAmount); }
        recipient.require_auth();
        extend_instance_ttl(&env);
        if amount > Self::claimable(env.clone(), recipient.clone(), asset.clone()) {
            return Err(Error::InsufficientClaimable);
        }

        let mut remaining = amount;
        let index_key = DataKey::RecipientIndex(recipient.clone());
        let ids: Vec<u64> = env.storage().persistent().get(&index_key).unwrap_or_else(|| Vec::new(&env));
        for grant_id in ids.iter() {
            if remaining == 0 { break; }
            let key = DataKey::GrantRecord(grant_id);
            let mut record: GrantRecord = match env.storage().persistent().get(&key) { Some(r) => r, None => continue };
            if record.recipient != recipient || record.asset != asset { continue; }
            if let Some(expires_at) = env.storage().persistent().get::<_, u64>(&DataKey::GrantExpiry(grant_id)) {
                if env.ledger().timestamp() >= expires_at { continue; }
            }
            let unclaimed = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).unwrap_or(0);
            if unclaimed <= 0 { continue; }
            let take = remaining.min(unclaimed);
            record.claimed = record.claimed.checked_add(take).ok_or(Error::ArithmeticOverflow)?;
            remaining = remaining.checked_sub(take).ok_or(Error::ArithmeticOverflow)?;
            env.storage().persistent().set(&key, &record);
            extend_history_ttl(&env, &key);
        }

        let mut claimed = balances(&env, &DataKey::Claimed);
        let balance_key = (recipient, asset);
        let current = claimed.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        claimed.set(balance_key, updated);
        env.storage().instance().set(&DataKey::Claimed, &claimed);
        Ok(())
    }

    pub fn revoke(env: Env, admin: Address, grant_id: u64) -> Result<i128, Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        extend_history_ttl(&env, &key);
        Ok(reclaimable)
    }

    pub fn total_granted(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Granted).get((recipient, asset)).unwrap_or(0)
    }

    pub fn total_claimed(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0)
    }

    pub fn claimable(env: Env, recipient: Address, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        let granted = balances(&env, &DataKey::Granted).get((recipient.clone(), asset.clone())).unwrap_or(0);
        let claimed = balances(&env, &DataKey::Claimed).get((recipient, asset)).unwrap_or(0);
        granted.checked_sub(claimed).unwrap_or(0)
    }

    pub fn treasury_balance(env: Env, asset: Address) -> i128 {
        extend_instance_ttl(&env);
        treasury(&env).get(asset).unwrap_or(0)
    }

    pub fn is_grant_processed(env: Env, grant_id: u64) -> bool {
        extend_instance_ttl(&env);
        if env.storage().persistent().has(&DataKey::GrantId(grant_id)) { return true; }
        let first: Option<u64> = env.storage().instance().get(&DataKey::FirstGrantId);
        let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
        matches!((first, last), (Some(first), Some(last)) if grant_id >= first && grant_id <= last)
    }

    pub fn archived_totals(env: Env, recipient: Address, asset: Address) -> ArchivedTotals {
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .get::<_, Map<(Address, Address), ArchivedTotals>>(&DataKey::ArchivedTotals)
            .and_then(|totals| totals.get((recipient, asset)))
            .unwrap_or_else(ArchivedTotals::zero)
    }

    pub fn revoked_amount(env: Env, grant_id: u64) -> i128 {
        let record: Option<GrantRecord> = env.storage().persistent().get(&DataKey::GrantRecord(grant_id));
        record.map(|r| r.revoked).unwrap_or(0)
    }

    pub fn reward_history(env: Env, recipient: Address, offset: u32, limit: u32) -> Result<Vec<GrantRecord>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE { return Err(Error::InvalidPageSize); }
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        let total = ids.len();
        let mut page = Vec::new(&env);
        if offset >= total { return Ok(page); }
        let end = (offset + limit).min(total);
        for i in offset..end {
            let grant_id = ids.get(i).unwrap();
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&DataKey::GrantRecord(grant_id)) {
                page.push_back(record);
            }
            .instance()
            .get::<_, Map<(Address, Address), ArchivedTotals>>(&DataKey::ArchivedTotals)
            .and_then(|totals| totals.get((recipient, asset)))
            .unwrap_or_else(ArchivedTotals::zero)
    }

    pub fn archived_totals_page(
        env: Env,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<((Address, Address), ArchivedTotals)>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE {
            return Err(Error::InvalidPageSize);
        }
        extend_instance_ttl(&env);
        let totals: Map<(Address, Address), ArchivedTotals> = env
            .storage()
            .instance()
            .get(&DataKey::ArchivedTotals)
            .unwrap_or_else(|| Map::new(&env));
        let keys = totals.keys();
        let total = keys.len();
        let mut page = Vec::new(&env);
        if offset >= total {
            return Ok(page);
        }
        let end = (offset + limit).min(total);
        let mut i = offset;
        while i < end {
            let key = keys.get(i).unwrap();
            if let Some(value) = totals.get(key.clone()) {
                page.push_back((key, value));
            }
            i += 1;
        }
        Ok(page)
    }

    pub fn grant_count(env: Env, recipient: Address) -> u32 {
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        ids.len()
    }

    fn require_active_admin(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin == *caller => Ok(()), _ => Err(Error::Unauthorized) }
    }

    fn require_admin_if_configured(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin != *caller => Err(Error::Unauthorized), _ => Ok(()) }
    }

    fn require_grants_not_paused(env: &Env) -> Result<(), Error> {
        let paused: bool = env.storage().instance().get(&DataKey::Paused).unwrap_or(false);
        if paused { Err(Error::GrantsPaused) } else { Ok(()) }
    }

    fn is_supported_role(role: &Symbol) -> bool {
        *role == ROLE_SUBMITTER || *role == ROLE_VERIFIER
    }

    fn apply_grant(env: &Env, recipient: Address, asset: Address, amount: i128, grant_id: u64) -> Result<(), Error> {
        if Self::is_grant_processed(env.clone(), grant_id) { return Err(Error::DuplicateGrant); }

        let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
        let (first_id, last_id) = match last {
            Some(last) => {
                let next = last.checked_add(1).ok_or(Error::GrantIdNotSequential)?;
                if grant_id != next { return Err(Error::GrantIdNotSequential); }
                let first = env.storage().instance().get(&DataKey::FirstGrantId).unwrap_or(grant_id);
                (first, grant_id)
            }
            None => (grant_id, grant_id),
        };

        let mut ids = grant_ids(env);
        if ids.len() >= MAX_GRANT_HISTORY {
            Self::archive_settled_one(env, &mut ids)?;
            if ids.len() >= MAX_GRANT_HISTORY { return Err(Error::HistoryFull); }
        }

        let mut funds = treasury(env);
        let available = funds.get(asset.clone()).unwrap_or(0);
        if amount > available { return Err(Error::InsufficientTreasury); }

        let mut granted = balances(env, &DataKey::Granted);
        let balance_key = (recipient.clone(), asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let updated_funds = available.checked_sub(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset.clone(), updated_funds);

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().instance().set(&DataKey::FirstGrantId, &first_id);
        env.storage().instance().set(&DataKey::LastGrantId, &last_id);

        let record_key = DataKey::GrantRecord(grant_id);
        env.storage().persistent().set(&record_key, &GrantRecord {
            recipient: recipient.clone(), asset, amount, claimed: 0, revoked: 0,
        });
        env.storage().persistent().set(&DataKey::GrantId(grant_id), &true);
        extend_history_ttl(env, &record_key);
        extend_history_ttl(env, &DataKey::GrantId(grant_id));
        push_recipient_index(env, &recipient, grant_id);

        ids.push_back(grant_id);
        env.storage().persistent().set(&DataKey::GrantIds, &ids);
        extend_history_ttl(env, &DataKey::GrantIds);
        Ok(())
    }

    pub fn set_grant_expiry(
        env: Env,
        admin: Address,
        grant_id: u64,
        expires_at: u64,
    ) -> Result<(), Error> {
        admin.require_auth();
        Self::require_admin_if_configured(&env, &admin)?;
        extend_instance_ttl(&env);
        if expires_at == 0 { return Err(Error::InvalidExpiry); }
        let key = DataKey::GrantRecord(grant_id);
        let _record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        env.storage().persistent().set(&DataKey::GrantExpiry(grant_id), &expires_at);
        extend_history_ttl(&env, &DataKey::GrantExpiry(grant_id));
        Ok(())
    }

    pub fn grant_expiry(env: Env, grant_id: u64) -> Option<u64> {
        env.storage().persistent().get(&DataKey::GrantExpiry(grant_id))
    }

    pub fn expire_grant(env: Env, grant_id: u64) -> Result<i128, Error> {
        extend_instance_ttl(&env);
        let expires_at: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::GrantExpiry(grant_id))
            .ok_or(Error::InvalidExpiry)?;
        let now = env.ledger().timestamp();
        if now < expires_at { return Err(Error::InvalidExpiry); }
        let key = DataKey::GrantRecord(grant_id);
        let mut record: GrantRecord = env.storage().persistent().get(&key).ok_or(Error::GrantNotFound)?;
        let reclaimable = record.amount.checked_sub(record.claimed).and_then(|v| v.checked_sub(record.revoked)).ok_or(Error::ArithmeticOverflow)?;
        if reclaimable == 0 {
            if record.claimed == record.amount { return Err(Error::GrantAlreadyClaimed); }
            return Err(Error::GrantAlreadyRevoked);
        }

        let mut granted = balances(&env, &DataKey::Granted);
        let balance_key = (record.recipient.clone(), record.asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let role_totals = match env.storage().persistent().get::<_, Symbol>(&DataKey::GrantRole(grant_id)) {
            Some(role) => {
                let mut by_role = role_balances(&env);
                let role_key = (record.recipient.clone(), role, record.asset.clone());
                let role_current = by_role.get(role_key.clone()).unwrap_or(0);
                let role_updated = role_current.checked_sub(reclaimable).ok_or(Error::ArithmeticOverflow)?;
                by_role.set(role_key, role_updated);
                Some(by_role)
            }
            None => None,
        };

        let mut funds = treasury(&env);
        let available = funds.get(record.asset.clone()).unwrap_or(0);
        let updated_funds = available.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        funds.set(record.asset.clone(), updated_funds);
        record.revoked = record.revoked.checked_add(reclaimable).ok_or(Error::ArithmeticOverflow)?;
        let mut reasons: Vec<(u32, i128)> = env
            .storage()
            .persistent()
            .get(&DataKey::RevocationReasons(grant_id))
            .unwrap_or_else(|| Vec::new(&env));
        reasons.push_back((REVOCATION_REASON_ADMINISTRATIVE_CORRECTION, reclaimable));

        env.storage().instance().set(&DataKey::Granted, &granted);
        if let Some(by_role) = role_totals {
            env.storage().instance().set(&DataKey::GrantedByRole, &by_role);
        }
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().persistent().set(&key, &record);
        env.storage().persistent().set(&DataKey::RevocationReasons(grant_id), &reasons);
        env.storage().persistent().remove(&DataKey::GrantExpiry(grant_id));
        extend_history_ttl(&env, &key);
        extend_history_ttl(&env, &DataKey::RevocationReasons(grant_id));
        Ok(reclaimable)
    }

    pub fn revoked_amount(env: Env, grant_id: u64) -> i128 {
        let record: Option<GrantRecord> = env.storage().persistent().get(&DataKey::GrantRecord(grant_id));
        record.map(|r| r.revoked).unwrap_or(0)
    }

    pub fn reward_history(env: Env, recipient: Address, offset: u32, limit: u32) -> Result<Vec<GrantRecord>, Error> {
        if limit == 0 || limit > MAX_HISTORY_PAGE_SIZE { return Err(Error::InvalidPageSize); }
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        let total = ids.len();
        let mut page = Vec::new(&env);
        if offset >= total { return Ok(page); }
        let end = (offset + limit).min(total);
        for i in offset..end {
            let grant_id = ids.get(i).unwrap();
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&DataKey::GrantRecord(grant_id)) {
                page.push_back(record);
            }
        }
        Ok(page)
    }

    pub fn grant_count(env: Env, recipient: Address) -> u32 {
        let key = DataKey::RecipientIndex(recipient);
        let ids: Vec<u64> = env.storage().persistent().get(&key).unwrap_or_else(|| Vec::new(&env));
        ids.len()
    }

    fn require_active_admin(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin == *caller => Ok(()), _ => Err(Error::Unauthorized) }
    }

    fn require_admin_if_configured(env: &Env, caller: &Address) -> Result<(), Error> {
        let current: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        match current { Some(admin) if admin != *caller => Err(Error::Unauthorized), _ => Ok(()) }
    }

    fn require_grants_not_paused(env: &Env) -> Result<(), Error> {
        let paused: bool = env.storage().instance().get(&DataKey::Paused).unwrap_or(false);
        if paused { Err(Error::GrantsPaused) } else { Ok(()) }
    }

    fn is_supported_role(role: &Symbol) -> bool {
        *role == ROLE_SUBMITTER || *role == ROLE_VERIFIER
    }

    fn apply_grant(env: &Env, recipient: Address, asset: Address, amount: i128, grant_id: u64) -> Result<(), Error> {
        if Self::is_grant_processed(env.clone(), grant_id) { return Err(Error::DuplicateGrant); }

        let last: Option<u64> = env.storage().instance().get(&DataKey::LastGrantId);
        let (first_id, last_id) = match last {
            Some(last) => {
                let next = last.checked_add(1).ok_or(Error::GrantIdNotSequential)?;
                if grant_id != next { return Err(Error::GrantIdNotSequential); }
                let first = env.storage().instance().get(&DataKey::FirstGrantId).unwrap_or(grant_id);
                (first, grant_id)
            }
            None => (grant_id, grant_id),
        };

        let mut ids = grant_ids(env);
        if ids.len() >= MAX_GRANT_HISTORY {
            Self::archive_settled_one(env, &mut ids)?;
            if ids.len() >= MAX_GRANT_HISTORY { return Err(Error::HistoryFull); }
        }

        let mut funds = treasury(env);
        let available = funds.get(asset.clone()).unwrap_or(0);
        if amount > available { return Err(Error::InsufficientTreasury); }

        let mut granted = balances(env, &DataKey::Granted);
        let balance_key = (recipient.clone(), asset.clone());
        let current = granted.get(balance_key.clone()).unwrap_or(0);
        let updated = current.checked_add(amount).ok_or(Error::ArithmeticOverflow)?;
        granted.set(balance_key, updated);

        let updated_funds = available.checked_sub(amount).ok_or(Error::ArithmeticOverflow)?;
        funds.set(asset.clone(), updated_funds);

        env.storage().instance().set(&DataKey::Granted, &granted);
        env.storage().instance().set(&DataKey::Treasury, &funds);
        env.storage().instance().set(&DataKey::FirstGrantId, &first_id);
        env.storage().instance().set(&DataKey::LastGrantId, &last_id);

        let record_key = DataKey::GrantRecord(grant_id);
        env.storage().persistent().set(&record_key, &GrantRecord {
            recipient: recipient.clone(), asset, amount, claimed: 0, revoked: 0,
        });
        env.storage().persistent().set(&DataKey::GrantId(grant_id), &true);
        extend_history_ttl(env, &record_key);
        extend_history_ttl(env, &DataKey::GrantId(grant_id));
        push_recipient_index(env, &recipient, grant_id);

        ids.push_back(grant_id);
        env.storage().persistent().set(&DataKey::GrantIds, &ids);
        extend_history_ttl(env, &DataKey::GrantIds);
        Ok(())
    }

    fn archive_settled_one(env: &Env, ids: &mut Vec<u64>) -> Result<(), Error> {
        let mut retained = Vec::new(env);
        let mut archived = false;
        for grant_id in ids.iter() {
            let key = DataKey::GrantRecord(grant_id);
            if let Some(record) = env.storage().persistent().get::<_, GrantRecord>(&key) {
                if !archived && record.claimed.checked_add(record.revoked).unwrap_or(i128::MAX) == record.amount {
                    let mut totals: Map<(Address, Address), ArchivedTotals> = env
                        .storage().instance().get(&DataKey::ArchivedTotals)
                        .unwrap_or_else(|| Map::new(env));
                    let balance_key = (record.recipient.clone(), record.asset.clone());
                    let mut value = totals.get(balance_key.clone()).unwrap_or_else(ArchivedTotals::zero);
                    value.grant_count = value.grant_count.checked_add(1).ok_or(Error::ArithmeticOverflow)?;
                    value.granted = value.granted.checked_add(record.amount).ok_or(Error::ArithmeticOverflow)?;
                    value.claimed = value.claimed.checked_add(record.claimed).ok_or(Error::ArithmeticOverflow)?;
                    value.revoked = value.revoked.checked_add(record.revoked).ok_or(Error::ArithmeticOverflow)?;
                    totals.set(balance_key, value);
                    env.storage().instance().set(&DataKey::ArchivedTotals, &totals);
                    env.storage().persistent().remove(&key);
                    env.storage().persistent().remove(&DataKey::GrantId(grant_id));
                    archived = true;
                } else {
                    retained.push_back(grant_id);
                }
            }
        }
        env.storage().persistent().set(&DataKey::GrantIds, &retained);
        extend_history_ttl(env, &DataKey::GrantIds);
        *ids = retained;
        Ok(())
    }
}
*/
// COMMENT_BLOCK_END
*/
