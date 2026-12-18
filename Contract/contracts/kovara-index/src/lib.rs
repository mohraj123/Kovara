#![no_std]
//! `KovaraIndex` — aggregates verified prices into the daily `KVI`
//! (Kōvara Value Index) per country.
//!
//! CT-001 scaffolding: wires the contract to the Soroban SDK and stores one
//! daily index value per country/date. The aggregation and rounding policies
//! for the daily index are owned by later contract issues.
//!
//! # Country identifiers are a closed set
//!
//! Every entry point that takes a `country` first checks it against
//! [`registry::COUNTRY_CODES`], which mirrors `PriceVault`'s registry. Writes
//! refuse an unsupported identifier with [`Error::InvalidCountry`] before
//! authorization or any storage access; reads report it as "not found"
//! (`None`, or `0` for a revision count). An unsupported country never reaches
//! a storage key.
//!
//! # Write-once daily values
//!
//! A `(country, date)` entry is immutable after its first successful write.
//! Both publication paths — [`KovaraIndex::set_daily_index`] and
//! [`KovaraIndex::set_daily_index_windowed`] — refuse to overwrite an occupied
//! key with [`Error::DuplicateWrite`], so a retried or replayed aggregation
//! transaction cannot silently replace a published index.
//!
//! The only way to change a published value is the explicit correction path:
//! [`KovaraIndex::set_correction_authority`] configures the single address
//! allowed to correct values, and [`KovaraIndex::correct_daily_index`] requires
//! that address to sign. With no authority configured, no correction is
//! possible — the history is immutable by default.
//!
//! # A stale observation is a wrong answer, not a warning
//!
//! `set_daily_index` takes a value and a date and stores it. It has no way to
//! tell whether the observation behind that value was still fresh when it was
//! written, so an expired price folded into a daily index is indistinguishable
//! from a correct one — there is no error anywhere, only a silently wrong
//! number that downstream consumers read.
//!
//! [`KovaraIndex::set_daily_index_windowed`] closes that. The caller supplies
//! the window the observation came from, and the contract applies the same
//! predicate `PriceVault` uses:
//!
//! ```text
//! valid_from <= query_ts < valid_until
//! ```
//!
//! Lower bound inclusive, upper bound exclusive, so consecutive non-overlapping
//! windows never both claim a ledger. The check runs **before** `require_auth`
//! and before any write, so a stale write costs the caller one failed
//! transaction and leaves the previous index value intact.
//!
//! The predicate itself is [`KovaraIndex::is_fresh`], a pure view, so a caller
//! can ask the question without submitting a transaction.
//!
//! # Accepted ranges (all bounds inclusive)
//!
//! | Input                         | Range                                         |
//! |-------------------------------|-----------------------------------------------|
//! | daily value (publish/correct) | `KVI_MIN..=KVI_MAX`                           |
//! | correction reason (bytes)     | `CORRECTION_REASON_MIN_LEN..=CORRECTION_REASON_MAX_LEN` |
//! | component weight (bps)        | `MIN_WEIGHT_BPS..=MAX_WEIGHT_BPS`, sum = `WEIGHT_SCALE` |
//! | weighted components           | `1..=MAX_WEIGHTED_COMPONENTS`                 |
//! | confidence (bps)              | `0..=MAX_CONFIDENCE_BPS`                      |
//! | source count                  | `1..`                                         |
//!
//! # Delayed updater rotation
//!
//! Replacing the active updater is two-step: the admin nominates with
//! [`KovaraIndex::rotate_updater`], and the nominee calls
//! [`KovaraIndex::accept_updater_rotation`] no earlier than
//! [`UPDATER_ROTATION_DELAY`] seconds later. Until that valid acceptance the
//! active updater remains in control and the nominee cannot publish.

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, Address, BytesN, Env, Symbol, Vec,
};

// ── Identifier registry ──────────────────────────────────────────────────────

/// Country identifiers recognised by this contract.
///
/// The list is intentionally identical to `PriceVault`'s `registry::COUNTRY_CODES`
/// so that a country accepted for a price submission is also accepted for an
/// index write or read, and nothing else is. It is copied rather than imported
/// so each contract can be deployed and versioned independently; keeping the
/// two lists in sync is part of a registry upgrade.
pub mod registry {
    use soroban_sdk::{Env, Symbol};

    /// Supported ISO 3166-1 alpha-2 country codes — mirrors `PriceVault`.
    pub const COUNTRY_CODES: &[&str] = &[
        "US", "GB", "NG", "KE", "IN", "BR", "DE", "FR", "JP", "CN", "ZA", "GH", "EG", "TZ", "UG",
        "ET", "PH", "ID", "MX", "AR",
    ];

    /// Whether `country` is a supported ISO 3166-1 alpha-2 identifier.
    ///
    /// Pure: no storage access, no ledger access, no events.
    pub fn is_supported_country(env: &Env, country: &Symbol) -> bool {
        COUNTRY_CODES
            .iter()
            .any(|code| &Symbol::new(env, code) == country)
    }
}

/// Maximum allowed KVI value (fixed-point, 8 decimal places).
/// Represents 1 000 000.00000000 — one million units.
/// Values above this ceiling are rejected as out-of-range.
pub const KVI_MAX: i128 = 100_000_000_000_000; // 1 000 000 × 10^8

/// Smallest accepted KVI value. Daily values are strictly positive, so the
/// accepted range for every publication *and* correction path is
/// `KVI_MIN..=KVI_MAX`, both ends inclusive.
pub const KVI_MIN: i128 = 1;

/// Minimum length, in bytes, of a correction reason (CT-36). A correction with
/// an empty reason would leave the audit trail unable to say *why* a published
/// value changed, so it is refused.
pub const CORRECTION_REASON_MIN_LEN: u32 = 1;

/// Maximum length, in bytes, of a correction reason (CT-36). Bounds the
/// storage cost of each revision entry. The accepted range is
/// `CORRECTION_REASON_MIN_LEN..=CORRECTION_REASON_MAX_LEN`, both inclusive.
pub const CORRECTION_REASON_MAX_LEN: u32 = 256;

/// Delay, in ledger-timestamp seconds, between an updater rotation being
/// nominated and the nominee being allowed to accept it (CT-35). Until a valid
/// acceptance the active updater keeps publishing and the nominee cannot.
/// Minimum delay between nominating a new correction authority and acceptance (CT-37).
pub const CORRECTION_AUTHORITY_ROTATION_DELAY: u64 = 86_400;

/// Inclusive upper bound on the number of dates returned by a range query (CT-33).
pub const MAX_DATE_RANGE_SPAN: u64 = 366;

pub const UPDATER_ROTATION_DELAY: u64 = 86_400; // 24 hours

/// Fixed-point scale for component weights, in basis points (CT-31). The
/// weights of a weighted aggregation must sum to exactly this value.
pub const WEIGHT_SCALE: u32 = 10_000;

/// Smallest accepted component weight, in basis points (inclusive). A zero
/// weight would silently drop a component, so it is refused instead.
pub const MIN_WEIGHT_BPS: u32 = 1;

/// Largest accepted component weight, in basis points (inclusive).
pub const MAX_WEIGHT_BPS: u32 = WEIGHT_SCALE;

/// Most components accepted by one weighted aggregation (inclusive).
pub const MAX_WEIGHTED_COMPONENTS: u32 = 32;

/// Largest accepted confidence score, in basis points (CT-32). `10_000` means
/// full confidence; the accepted range is `0..=MAX_CONFIDENCE_BPS`.
pub const MAX_CONFIDENCE_BPS: u32 = 10_000;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    /// A zero date is reserved and never valid for a daily record.
    InvalidDate = 1,
    /// A daily index value must be strictly positive.
    NonPositiveValue = 23,
    /// A daily index value exceeds the documented fixed-point ceiling [`KVI_MAX`].
    IndexValueTooHigh = 22,
    /// The supplied window is empty or non-increasing: `valid_until <= valid_from`.
    /// Without a window there is nothing to compare `query_ts` against.
    InvalidWindow = 2,
    /// `query_ts` is at or after `valid_until` — the observation had already
    /// expired when the index was written.
    StaleSubmission = 3,
    /// `query_ts` is before `valid_from` — the observation was not yet valid.
    NotYetValid = 4,
    /// A daily value already exists for `(country, date)`. Daily values are
    /// write-once; use the authorized correction path to change one.
    DuplicateWrite = 5,
    /// The caller is not the configured correction authority.
    Unauthorized = 6,
    /// No correction authority has been configured, so no correction is
    /// possible. Configuration is deliberate, never inferred from the caller.
    CorrectionAuthorityNotConfigured = 7,
    /// A correction authority has already been configured; the role is
    /// one-shot and cannot be handed to another address by a retry.
    AuthorityAlreadyConfigured = 8,
    /// No daily value exists for `(country, date)` to correct.
    NotFound = 9,
    /// The country identifier is not in the supported ISO 3166-1 alpha-2
    /// registry. Matches the guard `PriceVault` applies at its boundary.
    InvalidCountry = 10,
    /// No admin has been configured, so updater management is unavailable.
    AdminNotConfigured = 20,
    /// An admin has already been configured; the role is one-shot.
    AdminAlreadyConfigured = 21,
    /// A correction reason is shorter than [`CORRECTION_REASON_MIN_LEN`] bytes.
    ReasonTooShort = 24,
    /// A correction reason is longer than [`CORRECTION_REASON_MAX_LEN`] bytes.
    ReasonTooLong = 25,
    /// No updater rotation is pending, so there is nothing to accept or cancel.
    NoPendingRotation = 26,
    /// The nominee tried to accept before [`UPDATER_ROTATION_DELAY`] elapsed.
    RotationDelayNotElapsed = 27,
    /// No updater is configured yet, so there is nothing to rotate away from;
    /// use `set_updater` for the initial configuration.
    UpdaterNotConfigured = 28,
    /// An updater is already configured; replacing it requires the delayed
    /// rotation flow so the active updater stays in control until acceptance.
    UpdaterAlreadyConfigured = 29,
    /// A weighted aggregation was given no components.
    EmptyComponents = 30,
    /// The price and weight lists have different lengths.
    ComponentLengthMismatch = 31,
    /// More than [`MAX_WEIGHTED_COMPONENTS`] components were supplied.
    TooManyComponents = 32,
    /// A weight is outside `MIN_WEIGHT_BPS..=MAX_WEIGHT_BPS`.
    WeightOutOfRange = 33,
    /// The weights do not sum to exactly [`WEIGHT_SCALE`].
    WeightSumMismatch = 34,
    /// A confidence score is above [`MAX_CONFIDENCE_BPS`].
    InvalidConfidence = 35,
    /// A publication claims zero contributing sources.
    InvalidSourceCount = 36,
    /// No correction-authority rotation is pending (CT-37).
    NoPendingAuthorityRotation = 37,
    /// The nominee tried to accept the correction-authority transfer too early (CT-37).
    AuthorityRotationDelayNotElapsed = 38,
    /// `from_date > to_date`, or the span exceeds [`MAX_DATE_RANGE_SPAN`] (CT-33).
    InvalidDateRange = 39,
}



/// A nominated updater rotation waiting for acceptance (CT-35).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingUpdater {
    /// The address that may accept the rotation.
    pub updater: Address,
    /// Earliest ledger timestamp at which the nominee may accept.
    pub effective_at: u64,
}

/// A nominated correction-authority transfer waiting for acceptance (CT-37).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingCorrectionAuthority {
    /// The address that may accept the transfer.
    pub authority: Address,
    /// Earliest ledger timestamp at which the nominee may accept.
    pub effective_at: u64,
}

/// Confidence metadata attached to a daily value at its first publication
/// (CT-32). Write-once: no path, corrections included, ever rewrites it.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexMetadata {
    /// Confidence in the published value, `0..=MAX_CONFIDENCE_BPS`.
    pub confidence_bps: u32,
    /// Number of independent sources aggregated into the value, at least 1.
    pub source_count: u32,
    /// The updater that published the value.
    pub publisher: Address,
    /// Ledger sequence of the initial publication.
    pub ledger: u32,
    /// Ledger timestamp of the initial publication.
    pub timestamp: u64,
}

/// One entry in the append-only revision log of a `(country, date)` value.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Revision {
    pub value: i128,
    pub updater: Address,
    pub ledger: u32,
    pub timestamp: u64,
    /// `false` for the first publication, `true` for a correction.
    pub correction: bool,
    /// The value that was replaced; `0` for a first publication.
    pub old_value: i128,
    /// Human-readable reason for a correction; empty for a first publication.
    pub reason: soroban_sdk::String,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    /// `(country, date)` → daily index value.
    DailyIndex(Symbol, u64),
    /// `(country, date)` → the window the written value came from.
    DailyWindow(Symbol, u64),
    /// The single address allowed to correct published daily values.
    CorrectionAuthority,
    /// The admin who manages the updater.
    Admin,
    /// The single address allowed to publish daily values, once configured.
    Updater,
    /// `(country, date)` → number of revisions recorded.
    RevisionCount(Symbol, u64),
    /// `(country, date, index)` → revision entry.
    Revision(Symbol, u64, u32),
    /// A nominated updater rotation awaiting acceptance.
    PendingUpdater,
    /// A nominated correction-authority transfer awaiting acceptance (CT-37).
    PendingCorrectionAuthority,
    /// `(country, date)` → confidence metadata from the initial publication.
    DailyMetadata(Symbol, u64),
    SourceCommitment(Symbol, u64),
}

/// Largest number of revisions returned by one `get_revision_page` call.
pub const MAX_REVISION_PAGE: u32 = 20;

/// One page of a `(country, date)` revision history, oldest first.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevisionPage {
    pub revisions: Vec<Revision>,
    /// Cursor for the following page, or `None` at the end of the history.
    pub next_cursor: Option<u32>,
    pub total: u32,
}

#[contract]
pub struct KovaraIndex;

#[contractimpl]
impl KovaraIndex {
    /// Publish one daily index value for a country/date.
    ///
    /// Write-once: an existing `(country, date)` is refused with
    /// [`Error::DuplicateWrite`]. Use [`Self::correct_daily_index`] to change
    /// a published value.
    ///
    /// # Errors
    /// * [`Error::InvalidCountry`] — `country` is not in the supported registry.
    /// * [`Error::InvalidDate`] — `date == 0`.
    /// * [`Error::DuplicateWrite`] — this country/date already has a value.
    pub fn set_daily_index(
        env: Env,
        updater: Address,
        country: Symbol,
        date: u64,
        value: i128,
    ) -> Result<(), Error> {
        // 1. Pure checks, before auth and before any write.
        if !registry::is_supported_country(&env, &country) {
            return Err(Error::InvalidCountry);
        }
        if date == 0 {
            return Err(Error::InvalidDate);
        }
        Self::check_value(value)?;
        let key = DataKey::DailyIndex(country, date);
        if env.storage().persistent().has(&key) {
            return Err(Error::DuplicateWrite);
        }

        // 2. Auth only after every check.
        Self::check_updater(&env, &updater)?;
        updater.require_auth();
        env.storage().persistent().set(&key, &value);
        Self::push_revision(
            &env,
            &key,
            value,
            0,
            &soroban_sdk::String::from_str(&env, ""),
            &updater,
            false,
        );
        Ok(())
    }

    /// Read a stored daily index value, if present.
    ///
    /// Returns `None` for an unsupported `country` identifier, an unknown
    /// `(country, date)` pair, or a country that has never had a value written.
    pub fn get_daily_index(env: Env, country: Symbol, date: u64) -> Option<i128> {
        if !registry::is_supported_country(&env, &country) {
            return None;
        }
        env.storage()
            .persistent()
            .get(&DataKey::DailyIndex(country, date))
    }

    /// Bounded date-range daily-index query (CT-33).
    ///
    /// Returns one entry per calendar day in the closed interval
    /// `[from_date, to_date]`. Missing publications are represented as `0`
    /// (deterministic: never omitted, never panic). Unsupported countries
    /// yield an empty vector.
    ///
    /// # Limits
    /// * `from_date == 0` or `to_date == 0` → [`Error::InvalidDate`].
    /// * `from_date > to_date` → [`Error::InvalidDateRange`].
    /// * `to_date - from_date + 1 > MAX_DATE_RANGE_SPAN` → [`Error::InvalidDateRange`].
    pub fn get_daily_index_range(
        env: Env,
        country: Symbol,
        from_date: u64,
        to_date: u64,
    ) -> Result<Vec<i128>, Error> {
        if from_date == 0 || to_date == 0 {
            return Err(Error::InvalidDate);
        }
        if from_date > to_date {
            return Err(Error::InvalidDateRange);
        }
        let span = to_date - from_date + 1;
        if span > MAX_DATE_RANGE_SPAN {
            return Err(Error::InvalidDateRange);
        }
        if !registry::is_supported_country(&env, &country) {
            return Ok(Vec::new(&env));
        }
        let mut out = Vec::new(&env);
        let mut d = from_date;
        while d <= to_date {
            let v = env
                .storage()
                .persistent()
                .get(&DataKey::DailyIndex(country.clone(), d))
                .unwrap_or(0i128);
            out.push_back(v);
            d = d.saturating_add(1);
        }
        Ok(out)
    }


    /// # Is `query_ts` inside `[valid_from, valid_until)`?
    ///
    /// The single definition of freshness used by this contract, and the same
    /// half-open convention `PriceVault` applies to a submission's validity
    /// window. Pure: no storage, no ledger, no events.
    ///
    /// An empty or inverted window is never fresh, so the answer is `false`
    /// rather than an error — a caller asking a yes/no question should not have
    /// to unwrap a `Result` to get it.
    pub fn is_fresh(valid_from: u64, valid_until: u64, query_ts: u64) -> bool {
        valid_until > valid_from && query_ts >= valid_from && query_ts < valid_until
    }

    /// The window a stored daily index value came from, if it was written
    /// through [`Self::set_daily_index_windowed`].
    ///
    /// `None` for an unsupported `country` identifier, a value written through
    /// [`Self::set_daily_index`] (which carries no window), or an unknown key.
    /// That last distinction is the point: an index entry with no window cannot
    /// be re-checked for staleness later.
    pub fn get_daily_window(env: Env, country: Symbol, date: u64) -> Option<(u64, u64)> {
        if !registry::is_supported_country(&env, &country) {
            return None;
        }
        env.storage()
            .persistent()
            .get(&DataKey::DailyWindow(country, date))
    }

    /// # Write a daily index value, refusing a stale observation
    ///
    /// The freshness-gated form of [`Self::set_daily_index`]. The value is
    /// accepted only if `query_ts` falls inside `[valid_from, valid_until)`,
    /// and the window is stored alongside it so the entry can be re-checked by
    /// a later reader.
    ///
    /// Validation runs before `require_auth` and before any write, so a refused
    /// call leaves the previous index value and window byte-for-byte unchanged.
    ///
    /// Write-once, just like [`Self::set_daily_index`]: an occupied
    /// `(country, date)` is refused with [`Error::DuplicateWrite`] before any
    /// write, so the existing value and window stay byte-for-byte unchanged.
    ///
    /// # Errors
    /// * [`Error::InvalidCountry`] — `country` is not in the supported registry.
    /// * [`Error::InvalidDate`] — `date == 0`.
    /// * [`Error::InvalidWindow`] — `valid_until <= valid_from`.
    /// * [`Error::NotYetValid`] — `query_ts < valid_from`.
    /// * [`Error::StaleSubmission`] — `query_ts >= valid_until`.
    /// * [`Error::DuplicateWrite`] — this country/date already has a value.
    pub fn set_daily_index_windowed(
        env: Env,
        updater: Address,
        country: Symbol,
        date: u64,
        value: i128,
        valid_from: u64,
        valid_until: u64,
        query_ts: u64,
    ) -> Result<(), Error> {
        // 1. Pure predicates over the arguments, before auth and before storage.
        if !registry::is_supported_country(&env, &country) {
            return Err(Error::InvalidCountry);
        }
        if date == 0 {
            return Err(Error::InvalidDate);
        }
        if valid_until <= valid_from {
            return Err(Error::InvalidWindow);
        }
        if query_ts < valid_from {
            return Err(Error::NotYetValid);
        }
        if query_ts >= valid_until {
            return Err(Error::StaleSubmission);
        }
        Self::check_value(value)?;
        let key = DataKey::DailyIndex(country.clone(), date);
        if env.storage().persistent().has(&key) {
            return Err(Error::DuplicateWrite);
        }

        // 2. Auth only after every pure check.
        Self::check_updater(&env, &updater)?;
        updater.require_auth();

        // 3. Value and window land together, so an entry can never carry a
        //    value without the window that justifies it.
        env.storage().persistent().set(&key, &value);
        env.storage().persistent().set(
            &DataKey::DailyWindow(country, date),
            &(valid_from, valid_until),
        );
        Self::push_revision(
            &env,
            &key,
            value,
            0,
            &soroban_sdk::String::from_str(&env, ""),
            &updater,
            false,
        );

        Ok(())
    }

    /// Read a stored daily index value only if its window was fresh at
    /// `query_ts`.
    ///
    /// The read-side gate, for a caller that wants the same freshness
    /// guarantee the write side enforced. `None` covers four cases the caller
    /// can distinguish with [`Self::get_daily_window`] and [`Self::get_daily_index`]:
    /// an unsupported country, no entry, an entry written without a window, and
    /// an entry whose window has expired.
    pub fn get_fresh_daily_index(
        env: Env,
        country: Symbol,
        date: u64,
        query_ts: u64,
    ) -> Option<i128> {
        if !registry::is_supported_country(&env, &country) {
            return None;
        }
        let (valid_from, valid_until) = Self::get_daily_window(env.clone(), country.clone(), date)?;
        if !Self::is_fresh(valid_from, valid_until, query_ts) {
            return None;
        }
        Self::get_daily_index(env, country, date)
    }

    /// Configure the single address allowed to correct published daily values.
    ///
    /// One-shot: once set, the authority cannot be replaced, including by a
    /// retried transaction. `None` is never a fallback — with no authority
    /// configured, [`Self::correct_daily_index`] always fails, so a fresh
    /// contract has fully immutable history until an authority is explicitly
    /// chosen.
    ///
    /// # Errors
    /// * [`Error::AuthorityAlreadyConfigured`] — an authority already exists.
    pub fn set_correction_authority(env: Env, authority: Address) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::CorrectionAuthority) {
            return Err(Error::AuthorityAlreadyConfigured);
        }
        authority.require_auth();
        env.storage()
            .instance()
            .set(&DataKey::CorrectionAuthority, &authority);
        Ok(())
    }

    /// The configured correction authority, or `None` on a fresh contract.
    pub fn get_correction_authority(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::CorrectionAuthority)
    }


    /// Nominate a new correction authority (CT-37).
    ///
    /// Both the **nomination** and the later **acceptance** require authentication:
    /// the current authority must sign this call, and the nominee must sign
    /// [`Self::accept_correction_authority`]. Until acceptance, the current
    /// authority remains in force. A new nomination replaces any pending one
    /// and restarts the delay.
    ///
    /// # Errors
    /// * [`Error::CorrectionAuthorityNotConfigured`] — bootstrap with
    ///   [`Self::set_correction_authority`] first.
    /// * [`Error::Unauthorized`] — `authority` is not the current authority.
    pub fn nominate_correction_authority(
        env: Env,
        authority: Address,
        new_authority: Address,
    ) -> Result<(), Error> {
        let current: Address = env
            .storage()
            .instance()
            .get(&DataKey::CorrectionAuthority)
            .ok_or(Error::CorrectionAuthorityNotConfigured)?;
        if authority != current {
            return Err(Error::Unauthorized);
        }
        authority.require_auth();
        let effective_at = env
            .ledger()
            .timestamp()
            .saturating_add(CORRECTION_AUTHORITY_ROTATION_DELAY);
        env.storage().instance().set(
            &DataKey::PendingCorrectionAuthority,
            &PendingCorrectionAuthority {
                authority: new_authority.clone(),
                effective_at,
            },
        );
        env.events().publish(
            (soroban_sdk::symbol_short!("ca_prop"),),
            (current, new_authority, effective_at),
        );
        Ok(())
    }

    /// Nominee accepts a pending correction-authority transfer (CT-37).
    ///
    /// Requires the nominee's signature (`require_auth`). On success the
    /// pending nomination is cleared and the nominee becomes the sole
    /// correction authority.
    ///
    /// # Errors
    /// * [`Error::NoPendingAuthorityRotation`] — nothing has been nominated.
    /// * [`Error::Unauthorized`] — caller is not the nominee.
    /// * [`Error::AuthorityRotationDelayNotElapsed`] — accepted too early.
    pub fn accept_correction_authority(
        env: Env,
        new_authority: Address,
    ) -> Result<(), Error> {
        let pending: PendingCorrectionAuthority = env
            .storage()
            .instance()
            .get(&DataKey::PendingCorrectionAuthority)
            .ok_or(Error::NoPendingAuthorityRotation)?;
        if pending.authority != new_authority {
            return Err(Error::Unauthorized);
        }
        if env.ledger().timestamp() < pending.effective_at {
            return Err(Error::AuthorityRotationDelayNotElapsed);
        }
        new_authority.require_auth();
        let old: Option<Address> = env.storage().instance().get(&DataKey::CorrectionAuthority);
        env.storage()
            .instance()
            .set(&DataKey::CorrectionAuthority, &new_authority);
        env.storage()
            .instance()
            .remove(&DataKey::PendingCorrectionAuthority);
        env.events().publish(
            (soroban_sdk::symbol_short!("ca_acc"),),
            (old, new_authority),
        );
        Ok(())
    }

    /// Pending correction-authority nominee, if any (CT-37).
    pub fn get_pending_correction_authority(env: Env) -> Option<PendingCorrectionAuthority> {
        env.storage()
            .instance()
            .get(&DataKey::PendingCorrectionAuthority)
    }


    /// Correct an already published daily value.
    ///
    /// This is the *only* path that may replace a `(country, date)` value. The
    /// caller must be the configured authority and must authorize the call;
    /// an ordinary `updater` signing a second publication is refused with
    /// [`Error::DuplicateWrite`].
    ///
    /// The validity window recorded by a windowed publication is left intact:
    /// a correction fixes the value, not the observation window it came from.
    /// Confidence metadata recorded at the initial publication is likewise
    /// left untouched.
    ///
    /// # Accepted ranges
    /// * `value` — `KVI_MIN..=KVI_MAX`, the same range as a first publication.
    /// * `reason` — `CORRECTION_REASON_MIN_LEN..=CORRECTION_REASON_MAX_LEN`
    ///   bytes (UTF-8 length, not characters), both ends inclusive.
    ///
    /// # Errors
    /// * [`Error::InvalidCountry`] — `country` is not in the supported registry.
    /// * [`Error::InvalidDate`] — `date == 0`.
    /// * [`Error::NonPositiveValue`] / [`Error::IndexValueTooHigh`] — `value`
    ///   is outside `KVI_MIN..=KVI_MAX`.
    /// * [`Error::ReasonTooShort`] / [`Error::ReasonTooLong`] — `reason` is
    ///   outside the accepted length range.
    /// * [`Error::CorrectionAuthorityNotConfigured`] — no authority was set.
    /// * [`Error::Unauthorized`] — `authority` is not the configured one.
    /// * [`Error::NotFound`] — no published value exists for this country/date.
    pub fn correct_daily_index(
        env: Env,
        authority: Address,
        country: Symbol,
        date: u64,
        value: i128,
        reason: soroban_sdk::String,
    ) -> Result<(), Error> {
        // 1. Pure checks, before auth and before any write.
        if !registry::is_supported_country(&env, &country) {
            return Err(Error::InvalidCountry);
        }
        if date == 0 {
            return Err(Error::InvalidDate);
        }
        Self::check_value(value)?;
        Self::check_reason(&reason)?;
        let configured: Address = env
            .storage()
            .instance()
            .get(&DataKey::CorrectionAuthority)
            .ok_or(Error::CorrectionAuthorityNotConfigured)?;
        if configured != authority {
            return Err(Error::Unauthorized);
        }
        let key = DataKey::DailyIndex(country, date);
        if !env.storage().persistent().has(&key) {
            return Err(Error::NotFound);
        }

        // 2. Auth only after every check.
        authority.require_auth();
        let old_value: i128 = env.storage().persistent().get(&key).unwrap_or(0);
        env.storage().persistent().set(&key, &value);
        Self::push_revision(&env, &key, value, old_value, &reason, &authority, true);
        Ok(())
    }
}
// ── Updater authorization, rotation, revisions, admin correction ────────────

impl KovaraIndex {
    /// The single accepted range for a daily value: `KVI_MIN..=KVI_MAX`.
    fn check_value(value: i128) -> Result<(), Error> {
        if value < KVI_MIN {
            return Err(Error::NonPositiveValue);
        }
        if value > KVI_MAX {
            return Err(Error::IndexValueTooHigh);
        }
        Ok(())
    }

    /// Correction reasons must be
    /// `CORRECTION_REASON_MIN_LEN..=CORRECTION_REASON_MAX_LEN` bytes long.
    fn check_reason(reason: &soroban_sdk::String) -> Result<(), Error> {
        let len = reason.len();
        if len < CORRECTION_REASON_MIN_LEN {
            return Err(Error::ReasonTooShort);
        }
        if len > CORRECTION_REASON_MAX_LEN {
            return Err(Error::ReasonTooLong);
        }
        Ok(())
    }

    /// With no updater configured, publication stays open (legacy behaviour);
    /// once configured, only that address may publish.
    fn check_updater(env: &Env, updater: &Address) -> Result<(), Error> {
        match env
            .storage()
            .instance()
            .get::<_, Address>(&DataKey::Updater)
        {
            Some(configured) if configured != *updater => Err(Error::Unauthorized),
            _ => Ok(()),
        }
    }

    fn require_admin(env: &Env, admin: &Address) -> Result<(), Error> {
        let configured: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(Error::AdminNotConfigured)?;
        if configured != *admin {
            return Err(Error::Unauthorized);
        }
        admin.require_auth();
        Ok(())
    }

    fn push_revision(
        env: &Env,
        key: &DataKey,
        value: i128,
        old_value: i128,
        reason: &soroban_sdk::String,
        who: &Address,
        correction: bool,
    ) {
        if let DataKey::DailyIndex(country, date) = key {
            let count_key = DataKey::RevisionCount(country.clone(), *date);
            let count: u32 = env.storage().persistent().get(&count_key).unwrap_or(0);
            env.storage().persistent().set(
                &DataKey::Revision(country.clone(), *date, count),
                &Revision {
                    value,
                    updater: who.clone(),
                    ledger: env.ledger().sequence(),
                    timestamp: env.ledger().timestamp(),
                    correction,
                    old_value,
                    reason: reason.clone(),
                },
            );
            env.storage().persistent().set(&count_key, &(count + 1));
        }
    }
}

#[contractimpl]
impl KovaraIndex {
    /// Configure the admin. One-shot, like [`Self::set_correction_authority`].
    ///
    /// # Errors
    /// * [`Error::AdminAlreadyConfigured`] — an admin already exists.
    pub fn set_admin(env: Env, admin: Address) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(Error::AdminAlreadyConfigured);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        Ok(())
    }

    /// The configured admin, if any.
    pub fn get_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::Admin)
    }

    /// Admin sets the *initial* updater allowed to publish daily values.
    /// Emits `upd_set`.
    ///
    /// One-shot: once an updater is active it can only be replaced through the
    /// delayed rotation flow ([`Self::rotate_updater`] then
    /// [`Self::accept_updater_rotation`]), so this cannot be used to bypass
    /// the rotation delay.
    ///
    /// # Errors
    /// * [`Error::AdminNotConfigured`] / [`Error::Unauthorized`].
    /// * [`Error::UpdaterAlreadyConfigured`] — an updater is already active.
    pub fn set_updater(env: Env, admin: Address, updater: Address) -> Result<(), Error> {
        if env.storage().instance().has(&DataKey::Updater) {
            return Err(Error::UpdaterAlreadyConfigured);
        }
        Self::require_admin(&env, &admin)?;
        env.storage().instance().set(&DataKey::Updater, &updater);
        env.events()
            .publish((soroban_sdk::symbol_short!("upd_set"),), updater);
        Ok(())
    }

    /// The configured updater, or `None` while publication is still open.
    pub fn get_updater(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::Updater)
    }

    /// Admin nominates a new updater (CT-35: delayed rotation).
    ///
    /// Nothing changes hands yet: the active updater keeps publishing and the
    /// nominee is refused until it calls [`Self::accept_updater_rotation`] at
    /// or after `now + UPDATER_ROTATION_DELAY`. A new nomination replaces any
    /// pending one and restarts the delay. Emits `upd_prop` with
    /// `(current, nominee, effective_at)`.
    ///
    /// # Errors
    /// * [`Error::AdminNotConfigured`] / [`Error::Unauthorized`].
    /// * [`Error::UpdaterNotConfigured`] — no active updater to rotate from.
    pub fn rotate_updater(env: Env, admin: Address, new_updater: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let current: Address = env
            .storage()
            .instance()
            .get(&DataKey::Updater)
            .ok_or(Error::UpdaterNotConfigured)?;
        let effective_at = env
            .ledger()
            .timestamp()
            .saturating_add(UPDATER_ROTATION_DELAY);
        env.storage().instance().set(
            &DataKey::PendingUpdater,
            &PendingUpdater {
                updater: new_updater.clone(),
                effective_at,
            },
        );
        env.events().publish(
            (soroban_sdk::symbol_short!("upd_prop"),),
            (current, new_updater, effective_at),
        );
        Ok(())
    }

    /// The nominee accepts a pending rotation and becomes the active updater.
    ///
    /// A valid acceptance requires all of: a pending nomination, the caller
    /// being exactly the nominee, the ledger timestamp being at or after
    /// `effective_at`, and the nominee's signature. Any failure leaves the
    /// active updater in control and the nomination in place.
    /// Emits `upd_rot` with `(old, new)`.
    ///
    /// # Errors
    /// * [`Error::NoPendingRotation`] — nothing has been nominated.
    /// * [`Error::Unauthorized`] — the caller is not the nominee.
    /// * [`Error::RotationDelayNotElapsed`] — accepted too early.
    pub fn accept_updater_rotation(env: Env, new_updater: Address) -> Result<(), Error> {
        let pending: PendingUpdater = env
            .storage()
            .instance()
            .get(&DataKey::PendingUpdater)
            .ok_or(Error::NoPendingRotation)?;
        if pending.updater != new_updater {
            return Err(Error::Unauthorized);
        }
        if env.ledger().timestamp() < pending.effective_at {
            return Err(Error::RotationDelayNotElapsed);
        }
        new_updater.require_auth();
        let old: Option<Address> = env.storage().instance().get(&DataKey::Updater);
        env.storage()
            .instance()
            .set(&DataKey::Updater, &new_updater);
        env.storage().instance().remove(&DataKey::PendingUpdater);
        env.events()
            .publish((soroban_sdk::symbol_short!("upd_rot"),), (old, new_updater));
        Ok(())
    }

    /// Admin withdraws a pending nomination; the active updater is unchanged.
    /// Emits `upd_cncl` with the withdrawn nominee.
    ///
    /// # Errors
    /// * [`Error::AdminNotConfigured`] / [`Error::Unauthorized`].
    /// * [`Error::NoPendingRotation`] — nothing to cancel.
    pub fn cancel_updater_rotation(env: Env, admin: Address) -> Result<(), Error> {
        Self::require_admin(&env, &admin)?;
        let pending: PendingUpdater = env
            .storage()
            .instance()
            .get(&DataKey::PendingUpdater)
            .ok_or(Error::NoPendingRotation)?;
        env.storage().instance().remove(&DataKey::PendingUpdater);
        env.events()
            .publish((soroban_sdk::symbol_short!("upd_cncl"),), pending.updater);
        Ok(())
    }

    /// The pending updater nomination, if any.
    pub fn get_pending_updater(env: Env) -> Option<PendingUpdater> {
        env.storage().instance().get(&DataKey::PendingUpdater)
    }

    /// Admin correction path: distinct from the updater (who can only publish)
    /// and from the one-shot correction authority. Records a correction revision.
    ///
    /// `value` must be in `KVI_MIN..=KVI_MAX`, like every other write path.
    ///
    /// # Errors
    /// * [`Error::InvalidDate`], [`Error::NonPositiveValue`],
    ///   [`Error::IndexValueTooHigh`], [`Error::AdminNotConfigured`],
    /// * [`Error::InvalidCountry`] — `country` is not in the supported registry.
    /// * [`Error::InvalidDate`], [`Error::AdminNotConfigured`],
    ///   [`Error::Unauthorized`], [`Error::NotFound`].
    pub fn admin_correct_daily_index(
        env: Env,
        admin: Address,
        country: Symbol,
        date: u64,
        value: i128,
    ) -> Result<(), Error> {
        // The registry guard is first: an unsupported country is rejected
        // before auth and before any storage read or write.
        if !registry::is_supported_country(&env, &country) {
            return Err(Error::InvalidCountry);
        }
        if date == 0 {
            return Err(Error::InvalidDate);
        }
        Self::check_value(value)?;
        let key = DataKey::DailyIndex(country, date);
        let old_value: i128 = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(Error::NotFound)?;
        Self::require_admin(&env, &admin)?;
        env.storage().persistent().set(&key, &value);
        Self::push_revision(
            &env,
            &key,
            value,
            old_value,
            &soroban_sdk::String::from_str(&env, ""),
            &admin,
            true,
        );
        Ok(())
    }

    /// Number of revisions recorded for `(country, date)`.
    ///
    /// An unsupported `country` has no revisions, so it reads as `0` — the
    /// same answer as a supported country/date that was never published.
    pub fn get_revision_count(env: Env, country: Symbol, date: u64) -> u32 {
        if !registry::is_supported_country(&env, &country) {
            return 0;
        }
        env.storage()
            .persistent()
            .get(&DataKey::RevisionCount(country, date))
            .unwrap_or(0)
    }

    /// Revision `index` (0 = first publication).
    ///
    /// `None` for an unsupported `country`, an out-of-bounds index, or a
    /// country/date that has no revisions.
    pub fn get_revision(env: Env, country: Symbol, date: u64, index: u32) -> Option<Revision> {
        if !registry::is_supported_country(&env, &country) {
            return None;
        }
        env.storage()
            .persistent()
            .get(&DataKey::Revision(country, date, index))
    }
}

// ── Weighted aggregation (CT-31) and confidence metadata (CT-32) ────────────

#[contractimpl]
impl KovaraIndex {
    /// # Weighted average of component prices
    ///
    /// Pure view: no storage, no auth.
    ///
    /// ## Weight bounds
    /// * `1..=MAX_WEIGHTED_COMPONENTS` components, with `prices` and
    ///   `weights` the same length.
    /// * Each weight in `MIN_WEIGHT_BPS..=MAX_WEIGHT_BPS` basis points
    ///   (a zero weight is refused rather than silently dropping a component).
    /// * Weights sum to exactly [`WEIGHT_SCALE`] (`10_000` bps = 100 %).
    /// * Each price in `KVI_MIN..=KVI_MAX`.
    ///
    /// ## Rounding rule
    /// Round half up on the basis-point quotient:
    ///
    /// ```text
    /// index = (Σ priceᵢ · weightᵢ + WEIGHT_SCALE / 2) / WEIGHT_SCALE
    /// ```
    ///
    /// A fractional part of exactly one half rounds up; anything below rounds
    /// down. Because the result is a weighted average of in-range prices it is
    /// always in `KVI_MIN..=KVI_MAX`; it is re-checked anyway. The intermediate
    /// sum is at most `KVI_MAX · WEIGHT_SCALE` = 10¹⁸, well inside `i128`.
    ///
    /// # Errors
    /// * [`Error::EmptyComponents`], [`Error::ComponentLengthMismatch`],
    ///   [`Error::TooManyComponents`], [`Error::WeightOutOfRange`],
    ///   [`Error::WeightSumMismatch`], [`Error::NonPositiveValue`],
    ///   [`Error::IndexValueTooHigh`].
    pub fn compute_weighted_index(
        prices: soroban_sdk::Vec<i128>,
        weights: soroban_sdk::Vec<u32>,
    ) -> Result<i128, Error> {
        if prices.is_empty() {
            return Err(Error::EmptyComponents);
        }
        if prices.len() != weights.len() {
            return Err(Error::ComponentLengthMismatch);
        }
        if prices.len() > MAX_WEIGHTED_COMPONENTS {
            return Err(Error::TooManyComponents);
        }
        let mut weight_sum: u32 = 0;
        let mut weighted_sum: i128 = 0;
        for (price, weight) in prices.iter().zip(weights.iter()) {
            if !(MIN_WEIGHT_BPS..=MAX_WEIGHT_BPS).contains(&weight) {
                return Err(Error::WeightOutOfRange);
            }
            Self::check_value(price)?;
            weight_sum += weight;
            weighted_sum += price * weight as i128;
        }
        if weight_sum != WEIGHT_SCALE {
            return Err(Error::WeightSumMismatch);
        }
        let scale = WEIGHT_SCALE as i128;
        let index = (weighted_sum + scale / 2) / scale;
        Self::check_value(index)?;
        Ok(index)
    }

    /// Aggregate component prices with [`Self::compute_weighted_index`] and
    /// publish the result through [`Self::set_daily_index`] (same updater
    /// check, write-once rule and revision log). Returns the published value.
    ///
    /// # Errors
    /// Everything [`Self::compute_weighted_index`] and
    /// [`Self::set_daily_index`] return.
    pub fn set_daily_index_weighted(
        env: Env,
        updater: Address,
        country: Symbol,
        date: u64,
        prices: soroban_sdk::Vec<i128>,
        weights: soroban_sdk::Vec<u32>,
    ) -> Result<i128, Error> {
        let value = Self::compute_weighted_index(prices, weights)?;
        Self::set_daily_index(env, updater, country, date, value)?;
        Ok(value)
    }

    /// Publish a daily value together with its confidence metadata (CT-32).
    ///
    /// The metadata is captured once, with the initial publication, and is
    /// immutable from then on: there is no setter, a duplicate publication is
    /// refused before any write, and neither correction path touches it. Each
    /// later revision is appended to the revision log without rewriting the
    /// metadata or earlier revisions.
    ///
    /// # Accepted ranges
    /// * `confidence_bps` — `0..=MAX_CONFIDENCE_BPS`.
    /// * `source_count` — at least `1`.
    /// * `value` — `KVI_MIN..=KVI_MAX`.
    ///
    /// # Errors
    /// * [`Error::InvalidConfidence`], [`Error::InvalidSourceCount`], plus
    ///   everything [`Self::set_daily_index`] returns.
    pub fn set_daily_index_with_metadata(
        env: Env,
        updater: Address,
        country: Symbol,
        date: u64,
        value: i128,
        confidence_bps: u32,
        source_count: u32,
    ) -> Result<(), Error> {
        if confidence_bps > MAX_CONFIDENCE_BPS {
            return Err(Error::InvalidConfidence);
        }
        if source_count == 0 {
            return Err(Error::InvalidSourceCount);
        }
        Self::set_daily_index(env.clone(), updater.clone(), country.clone(), date, value)?;
        env.storage().persistent().set(
            &DataKey::DailyMetadata(country, date),
            &IndexMetadata {
                confidence_bps,
                source_count,
                publisher: updater,
                ledger: env.ledger().sequence(),
                timestamp: env.ledger().timestamp(),
            },
        );
        Ok(())
    }

    /// Confidence metadata recorded at the initial publication, if the value
    /// was published through [`Self::set_daily_index_with_metadata`].
    pub fn get_daily_metadata(env: Env, country: Symbol, date: u64) -> Option<IndexMetadata> {
        env.storage()
            .persistent()
            .get(&DataKey::DailyMetadata(country, date))
    }
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{
        testutils::{Address as _, Ledger},
        Env,
    };

    fn deploy(env: &Env) -> (KovaraIndexClient<'_>, Address) {
        let contract_id = env.register(KovaraIndex, ());
        (
            KovaraIndexClient::new(env, &contract_id),
            Address::generate(env),
        )
    }

    #[test]
    fn non_positive_values_are_rejected_before_persistence() {
        let env = Env::default();
        let (client, updater) = deploy(&env);
        let country = Symbol::new(&env, "NG");
        env.mock_all_auths();

        assert_eq!(
            client.try_set_daily_index(&updater, &country, &1, &0),
            Err(Ok(Error::NonPositiveValue))
        );
        assert_eq!(
            client.try_set_daily_index(&updater, &country, &1, &-5),
            Err(Ok(Error::NonPositiveValue))
        );
        assert_eq!(
            client.try_set_daily_index_windowed(&updater, &country, &1, &0, &1_000, &2_000, &1_500),
            Err(Ok(Error::NonPositiveValue))
        );
        assert_eq!(client.get_daily_index(&country, &1), None);
    }

    #[test]
    fn freshness_is_half_open() {
        let env = Env::default();
        let (client, _) = deploy(&env);

        // Lower bound inclusive.
        assert!(client.is_fresh(&1_000, &2_000, &1_000));
        // Interior.
        assert!(client.is_fresh(&1_000, &2_000, &1_500));
        assert!(client.is_fresh(&1_000, &2_000, &1_999));
        // Upper bound exclusive: 2_000 belongs to the next window.
        assert!(!client.is_fresh(&1_000, &2_000, &2_000));
        assert!(!client.is_fresh(&1_000, &2_000, &3_000));
        // Before the window.
        assert!(!client.is_fresh(&1_000, &2_000, &999));
        // An empty or inverted window is never fresh.
        assert!(!client.is_fresh(&1_000, &1_000, &1_000));
        assert!(!client.is_fresh(&2_000, &1_000, &1_500));
        // The largest representable window still holds.
        assert!(client.is_fresh(&0, &u64::MAX, &(u64::MAX - 1)));
        assert!(!client.is_fresh(&0, &u64::MAX, &u64::MAX));
    }

    #[test]
    fn a_windowed_write_is_accepted_inside_the_window_only() {
        let env = Env::default();
        let (client, updater) = deploy(&env);
        let country = Symbol::new(&env, "NG");
        env.mock_all_auths();

        // Exactly on the lower bound.
        client.set_daily_index_windowed(&updater, &country, &1, &1_500, &1_000, &2_000, &1_000);
        assert_eq!(client.get_daily_index(&country, &1), Some(1_500));

        // Exactly one before the upper bound, on a different date: each
        // `(country, date)` is write-once.
        client.set_daily_index_windowed(&updater, &country, &2, &1_600, &1_000, &2_000, &1_999);
        assert_eq!(client.get_daily_index(&country, &2), Some(1_600));

        // On the upper bound: expired.
        assert!(client
            .try_set_daily_index_windowed(&updater, &country, &3, &1_700, &1_000, &2_000, &2_000)
            .is_err());
        // Before the lower bound: not yet valid.
        assert!(client
            .try_set_daily_index_windowed(&updater, &country, &3, &1_700, &1_000, &2_000, &999)
            .is_err());

        // Both refusals left the previous values in place and wrote nothing.
        assert_eq!(client.get_daily_index(&country, &1), Some(1_500));
        assert_eq!(client.get_daily_index(&country, &2), Some(1_600));
        assert_eq!(client.get_daily_index(&country, &3), None);
    }

    #[test]
    fn a_windowed_write_validates_its_arguments() {
        let env = Env::default();
        let (client, updater) = deploy(&env);
        let country = Symbol::new(&env, "NG");
        env.mock_all_auths();

        // Zero date.
        assert!(client
            .try_set_daily_index_windowed(&updater, &country, &0, &100, &1_000, &2_000, &1_500)
            .is_err());
        // Empty window.
        assert!(client
            .try_set_daily_index_windowed(&updater, &country, &1, &100, &1_000, &1_000, &1_000)
            .is_err());
        // Inverted window.
        assert!(client
            .try_set_daily_index_windowed(&updater, &country, &1, &100, &2_000, &1_000, &1_500)
            .is_err());

        assert_eq!(client.get_daily_index(&country, &1), None);
        assert_eq!(client.get_daily_window(&country, &1), None);
    }

    #[test]
    fn a_stale_entry_drops_out_of_the_fresh_read_as_it_expires() {
        let env = Env::default();
        let (client, updater) = deploy(&env);
        let country = Symbol::new(&env, "NG");
        env.mock_all_auths();

        client.set_daily_index_windowed(&updater, &country, &1, &1_500, &1_000, &2_000, &1_500);

        // Inside the window the value is readable.
        assert_eq!(
            client.get_fresh_daily_index(&country, &1, &1_999),
            Some(1_500)
        );
        // The instant it expires, it is not — even though the raw record is
        // still there for audit.
        assert_eq!(client.get_fresh_daily_index(&country, &1, &2_000), None);
        assert_eq!(client.get_daily_index(&country, &1), Some(1_500));
        // And the window it was written under is readable for reconciliation.
        assert_eq!(client.get_daily_window(&country, &1), Some((1_000, 2_000)));
    }

    #[test]
    fn an_unwindowed_entry_is_never_fresh_and_says_so() {
        let env = Env::default();
        let (client, updater) = deploy(&env);
        let country = Symbol::new(&env, "NG");
        env.mock_all_auths();

        client.set_daily_index(&updater, &country, &1, &1_500);

        // The value is readable...
        assert_eq!(client.get_daily_index(&country, &1), Some(1_500));
        // ...but it carries no window, so freshness cannot be established.
        assert_eq!(client.get_daily_window(&country, &1), None);
        assert_eq!(client.get_fresh_daily_index(&country, &1, &1_500), None);
    }

    #[test]
    fn consecutive_windows_never_both_claim_a_date() {
        let env = Env::default();
        let (client, updater) = deploy(&env);
        let country = Symbol::new(&env, "NG");
        env.mock_all_auths();

        // Day 1 uses [1_000, 2_000), day 2 uses [2_000, 3_000).
        client.set_daily_index_windowed(&updater, &country, &1, &1_100, &1_000, &2_000, &1_100);
        client.set_daily_index_windowed(&updater, &country, &2, &1_200, &2_000, &3_000, &2_100);

        assert!(!client.is_fresh(&1_000, &2_000, &2_000));
        assert!(client.is_fresh(&2_000, &3_000, &2_000));

        // At 2_000 only day 2's entry is still fresh.
        assert_eq!(client.get_fresh_daily_index(&country, &1, &2_000), None);
        assert_eq!(
            client.get_fresh_daily_index(&country, &2, &2_000),
            Some(1_200)
        );

        // The ledger sequence is irrelevant to the window arithmetic: freshness
        // is decided by the caller-supplied observation timestamps.
        env.ledger().with_mut(|l| l.sequence_number = 99);
        assert_eq!(
            client.get_fresh_daily_index(&country, &2, &2_000),
            Some(1_200)
        );
    }
}

#[contractimpl]
impl KovaraIndex {
    /// Publish a daily index together with a commitment to the source data it
    /// was computed from (for example a SHA-256 of the input set).
    ///
    /// The commitment shares the value's write-once rule: it is stored only on
    /// first publication, so a replay is refused with `DuplicateWrite`, and
    /// corrections leave it unchanged. It is emitted as a `src_cmt` event.
    pub fn set_daily_index_with_commitment(
        env: Env,
        updater: Address,
        country: Symbol,
        date: u64,
        value: i128,
        commitment: BytesN<32>,
    ) -> Result<(), Error> {
        Self::set_daily_index(env.clone(), updater, country.clone(), date, value)?;
        env.storage().persistent().set(
            &DataKey::SourceCommitment(country.clone(), date),
            &commitment,
        );
        env.events().publish(
            (soroban_sdk::symbol_short!("src_cmt"), country, date),
            commitment,
        );
        Ok(())
    }

    /// The source commitment for a published value, if it was given one.
    pub fn get_source_commitment(env: Env, country: Symbol, date: u64) -> Option<BytesN<32>> {
        env.storage()
            .persistent()
            .get(&DataKey::SourceCommitment(country, date))
    }

    /// Read a page of the revision history, oldest first. Revisions are only
    /// appended, so a cursor keeps pointing at the same entry. `limit` is
    /// clamped to `1..=MAX_REVISION_PAGE`.
    pub fn get_revision_page(
        env: Env,
        country: Symbol,
        date: u64,
        cursor: u32,
        limit: u32,
    ) -> RevisionPage {
        let total = Self::get_revision_count(env.clone(), country.clone(), date);
        let end = cursor
            .saturating_add(limit.clamp(1, MAX_REVISION_PAGE))
            .min(total);
        let mut revisions = Vec::new(&env);
        for index in cursor..end {
            if let Some(revision) =
                Self::get_revision(env.clone(), country.clone(), date, index)
            {
                revisions.push_back(revision);
            }
        }
        RevisionPage {
            revisions,
            next_cursor: if end < total { Some(end) } else { None },
            total,
        }
    }
}
