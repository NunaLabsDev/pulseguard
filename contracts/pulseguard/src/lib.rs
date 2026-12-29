#![no_std]

pub mod adapters;
pub mod math;
pub mod types;

#[cfg(test)]
mod test;

use soroban_sdk::{
    contract, contractevent, contractimpl, contractmeta, Address, BytesN, ContractExecutable, Env,
    Symbol, Vec, I256,
};

use crate::adapters::read_source;
use crate::math::evaluate_readings;
use crate::types::{
    Asset, AssetConfig, AssetPolicy, AttackOverride, DataKey, GuardedQuote, OracleSource,
    PriceData, PulseError, SourceReading, SourceStatus,
};

contractmeta!(key = "version", val = "0.2.0");
contractmeta!(
    key = "source_repo",
    val = "https://github.com/NunaLabsDev/pulseguard"
);
contractmeta!(key = "standard", val = "SEP-40");

use pulseguard_math::{should_overwrite_history_bucket, validate_policy_pure};

/// Maximum upstream oracles allowed per asset (keeps invocation budget bounded and predictable).
pub const MAX_SOURCES_PER_ASSET: u32 = pulseguard_math::MAX_SOURCES_PER_ASSET as u32;
/// Maximum historical snapshots persisted per asset via `record_quote`.
pub const MAX_HISTORY_RECORDS: u32 = 24;
/// Persistent & Instance TTL hygiene thresholds (~14 days threshold, ~30 days extension at ~5s ledgers).
const TTL_THRESHOLD: u32 = 241_920;
const TTL_EXTEND_TO: u32 = 518_400;

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuoteRecorded {
    #[topic]
    pub asset: Asset,
    pub price: i128,
    pub timestamp: u64,
    pub spread_bps: u32,
    pub healthy_count: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CircuitTripped {
    #[topic]
    pub asset: Asset,
    pub reason: Symbol,
    pub healthy_count: u32,
    pub configured_count: u32,
    pub spread_bps: u32,
}

#[contract]
pub struct PulseGuardContract;

fn extend_instance_ttl(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn require_admin(env: &Env) -> Result<Address, PulseError> {
    let admin: Address = env
        .storage()
        .instance()
        .get(&DataKey::Admin)
        .ok_or(PulseError::NotInitialized)?;
    admin.require_auth();
    extend_instance_ttl(env);
    Ok(admin)
}

fn read_asset_config(env: &Env, asset: &Asset) -> Result<AssetConfig, PulseError> {
    let key = DataKey::AssetConfig(asset.clone());
    let cfg: AssetConfig = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(PulseError::AssetNotFound)?;
    env.storage()
        .persistent()
        .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
    Ok(cfg)
}

fn validate_policy(policy: &AssetPolicy, source_count: u32) -> Result<(), PulseError> {
    if source_count == 0 || source_count > MAX_SOURCES_PER_ASSET {
        return Err(PulseError::TooManySources);
    }
    if !validate_policy_pure(
        source_count,
        policy.min_quorum,
        policy.max_staleness_secs,
        policy.max_deviation_bps,
        policy.min_price,
        policy.max_price,
    ) {
        return Err(PulseError::InvalidConfig);
    }
    Ok(())
}

fn fetch_all_readings(env: &Env, cfg: &AssetConfig, out_decimals: u32) -> Vec<SourceReading> {
    let mut readings: Vec<SourceReading> = Vec::new(env);
    for source in cfg.sources.iter() {
        readings.push_back(read_source(env, &source, out_decimals));
    }
    readings
}

#[contractimpl]
impl PulseGuardContract {
    /// Initializes the PulseGuard SEP-40 aggregator contract atomically at deployment.
    pub fn __constructor(
        env: Env,
        admin: Address,
        base: Asset,
        decimals: u32,
        resolution: u32,
    ) -> Result<(), PulseError> {
        if decimals == 0 || decimals > 18 || resolution == 0 {
            return Err(PulseError::InvalidConfig);
        }
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(&DataKey::Paused, &false);
        env.storage().instance().set(&DataKey::BaseAsset, &base);
        env.storage().instance().set(&DataKey::Decimals, &decimals);
        env.storage()
            .instance()
            .set(&DataKey::Resolution, &resolution);
        let empty: Vec<Asset> = Vec::new(&env);
        env.storage().persistent().set(&DataKey::AssetList, &empty);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::AssetList, TTL_THRESHOLD, TTL_EXTEND_TO);
        extend_instance_ttl(&env);
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Admin Governance (strict require_auth on every state mutation)
    // -------------------------------------------------------------------------

    /// Registers or updates an asset with its upstream oracle sources and circuit-breaker policy.
    pub fn register_asset(
        env: Env,
        asset: Asset,
        sources: Vec<OracleSource>,
        policy: AssetPolicy,
    ) -> Result<(), PulseError> {
        require_admin(&env)?;
        validate_policy(&policy, sources.len())?;

        for s in sources.iter() {
            if s.source_decimals == 0 || s.source_decimals > 18 {
                return Err(PulseError::InvalidConfig);
            }
        }

        let cfg = AssetConfig {
            asset: asset.clone(),
            sources,
            policy,
        };
        let key = DataKey::AssetConfig(asset.clone());
        env.storage().persistent().set(&key, &cfg);
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);

        let mut list: Vec<Asset> = env
            .storage()
            .persistent()
            .get(&DataKey::AssetList)
            .unwrap_or_else(|| Vec::new(&env));
        if !list.contains(&asset) {
            list.push_back(asset);
            env.storage().persistent().set(&DataKey::AssetList, &list);
        }
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::AssetList, TTL_THRESHOLD, TTL_EXTEND_TO);
        Ok(())
    }

    /// Updates only the circuit-breaker policy for an already-registered asset.
    pub fn update_policy(env: Env, asset: Asset, policy: AssetPolicy) -> Result<(), PulseError> {
        require_admin(&env)?;
        let mut cfg = read_asset_config(&env, &asset)?;
        validate_policy(&policy, cfg.sources.len())?;
        cfg.policy = policy;
        let key = DataKey::AssetConfig(asset);
        env.storage().persistent().set(&key, &cfg);
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
        Ok(())
    }

    /// Removes a registered asset from active routing.
    pub fn remove_asset(env: Env, asset: Asset) -> Result<(), PulseError> {
        require_admin(&env)?;
        let key = DataKey::AssetConfig(asset.clone());
        if !env.storage().persistent().has(&key) {
            return Err(PulseError::AssetNotFound);
        }
        env.storage().persistent().remove(&key);
        env.storage()
            .persistent()
            .remove(&DataKey::PriceHistory(asset.clone()));
        let list: Vec<Asset> = env
            .storage()
            .persistent()
            .get(&DataKey::AssetList)
            .unwrap_or_else(|| Vec::new(&env));
        let mut updated: Vec<Asset> = Vec::new(&env);
        for item in list.iter() {
            if item != asset {
                updated.push_back(item);
            }
        }
        env.storage()
            .persistent()
            .set(&DataKey::AssetList, &updated);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::AssetList, TTL_THRESHOLD, TTL_EXTEND_TO);
        Ok(())
    }

    /// Emergency global kill-switch. When paused, SEP-40 `lastprice` fails closed (`None`).
    pub fn set_paused(env: Env, paused: bool) -> Result<(), PulseError> {
        require_admin(&env)?;
        env.storage().instance().set(&DataKey::Paused, &paused);
        Ok(())
    }

    /// Transfers administrative control immediately (requires both current admin and `new_admin`
    /// auth so a typo can never permanently brick governance).
    pub fn transfer_admin(env: Env, new_admin: Address) -> Result<(), PulseError> {
        require_admin(&env)?;
        new_admin.require_auth();
        env.storage().instance().remove(&DataKey::PendingAdmin);
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        Ok(())
    }

    /// Initiates a 2-step admin handover (`propose_admin` -> `accept_admin`).
    pub fn propose_admin(env: Env, new_admin: Address) -> Result<(), PulseError> {
        require_admin(&env)?;
        env.storage()
            .instance()
            .set(&DataKey::PendingAdmin, &new_admin);
        Ok(())
    }

    /// Completes a 2-step admin handover; must be authorized by the proposed admin.
    pub fn accept_admin(env: Env) -> Result<(), PulseError> {
        let pending: Address = env
            .storage()
            .instance()
            .get(&DataKey::PendingAdmin)
            .ok_or(PulseError::Unauthorized)?;
        pending.require_auth();
        env.storage().instance().remove(&DataKey::PendingAdmin);
        env.storage().instance().set(&DataKey::Admin, &pending);
        Ok(())
    }

    pub fn pending_admin(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::PendingAdmin)
    }

    /// Returns the PulseGuard contract version.
    pub fn version(_env: Env) -> u32 {
        2
    }

    /// Upgrades the contract WASM in place (SEP-40 stable contract address requirement).
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) -> Result<(), PulseError> {
        require_admin(&env)?;
        env.deployer()
            .update_current_contract(ContractExecutable::Wasm(new_wasm_hash));
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Standard SEP-40 Oracle Interface (Drop-in for Blend v2.1 / Templar / DeFindex)
    // -------------------------------------------------------------------------

    /// Returns the base asset in which all prices are denominated (e.g. `Other("USD")`).
    pub fn base(env: Env) -> Asset {
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .get(&DataKey::BaseAsset)
            .expect("not initialized")
    }

    /// Returns all assets currently registered in PulseGuard.
    pub fn assets(env: Env) -> Vec<Asset> {
        extend_instance_ttl(&env);
        let list: Vec<Asset> = env
            .storage()
            .persistent()
            .get(&DataKey::AssetList)
            .unwrap_or_else(|| Vec::new(&env));
        if env.storage().persistent().has(&DataKey::AssetList) {
            env.storage().persistent().extend_ttl(
                &DataKey::AssetList,
                TTL_THRESHOLD,
                TTL_EXTEND_TO,
            );
        }
        list
    }

    /// Returns the output decimal precision (14 by default, matching Blend/Reflector SEP-40).
    pub fn decimals(env: Env) -> u32 {
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .get(&DataKey::Decimals)
            .expect("not initialized")
    }

    /// Returns the nominal resolution in seconds (e.g. 300).
    pub fn resolution(env: Env) -> u32 {
        extend_instance_ttl(&env);
        env.storage()
            .instance()
            .get(&DataKey::Resolution)
            .expect("not initialized")
    }

    /// SEP-40 `lastprice`: live multi-oracle median with fail-closed circuit breaker.
    /// Returns `None` if paused, unregistered, stale, out of bounds, or quorum/spread fails.
    pub fn lastprice(env: Env, asset: Asset) -> Option<PriceData> {
        if Self::is_paused(env.clone()) {
            return None;
        }
        let quote = Self::guarded_quote(env, asset).ok()?;
        if quote.circuit_open || quote.price <= 0 {
            return None;
        }
        Some(PriceData {
            price: quote.price,
            timestamp: quote.timestamp,
        })
    }

    /// SEP-40 `price`: returns the closest recorded guarded snapshot at or before `timestamp`
    /// within `max_staleness_secs`, failing closed (`None`) if paused, delisted, or tripped.
    pub fn price(env: Env, asset: Asset, timestamp: u64) -> Option<PriceData> {
        if Self::is_paused(env.clone()) {
            return None;
        }
        let cfg = read_asset_config(&env, &asset).ok()?;
        let live = Self::guarded_quote(env.clone(), asset.clone()).ok()?;
        if live.circuit_open || live.price <= 0 {
            return None;
        }
        let history_key = DataKey::PriceHistory(asset.clone());
        if let Some(history) = env
            .storage()
            .persistent()
            .get::<DataKey, Vec<PriceData>>(&history_key)
        {
            env.storage()
                .persistent()
                .extend_ttl(&history_key, TTL_THRESHOLD, TTL_EXTEND_TO);
            let mut best: Option<PriceData> = None;
            for rec in history.iter() {
                if rec.timestamp <= timestamp
                    && timestamp.saturating_sub(rec.timestamp) <= cfg.policy.max_staleness_secs
                    && best.as_ref().is_none_or(|b| rec.timestamp >= b.timestamp)
                {
                    best = Some(rec);
                }
            }
            if best.is_some() {
                return best;
            }
        }
        let now = env.ledger().timestamp();
        let res = Self::resolution(env.clone()) as u64;
        if now.saturating_sub(timestamp) <= res {
            return Some(PriceData {
                price: live.price,
                timestamp: live.timestamp,
            });
        }
        None
    }

    /// SEP-40 `prices`: returns up to `records` most recent recorded guarded snapshots in
    /// newest-first order (matching Reflector / Blend v2 TWAP consumers). Fails closed (`None`)
    /// if paused, delisted, or live circuit breaker is open.
    pub fn prices(env: Env, asset: Asset, records: u32) -> Option<Vec<PriceData>> {
        if records == 0 || Self::is_paused(env.clone()) {
            return None;
        }
        let cfg = read_asset_config(&env, &asset).ok()?;
        let live = Self::guarded_quote(env.clone(), asset.clone()).ok()?;
        if live.circuit_open || live.price <= 0 {
            return None;
        }
        let now = env.ledger().timestamp();
        let max_age = cfg.policy.max_staleness_secs;
        let history_key = DataKey::PriceHistory(asset.clone());
        if let Some(history) = env
            .storage()
            .persistent()
            .get::<DataKey, Vec<PriceData>>(&history_key)
        {
            env.storage()
                .persistent()
                .extend_ttl(&history_key, TTL_THRESHOLD, TTL_EXTEND_TO);
            let len = history.len();
            if len > 0 {
                let mut out: Vec<PriceData> = Vec::new(&env);
                for i in (0..len).rev() {
                    if out.len() >= records {
                        break;
                    }
                    if let Some(item) = history.get(i) {
                        if now.saturating_sub(item.timestamp) <= max_age {
                            out.push_back(item);
                        }
                    }
                }
                if !out.is_empty() {
                    return Some(out);
                }
            }
        }
        let mut out = Vec::new(&env);
        out.push_back(PriceData {
            price: live.price,
            timestamp: live.timestamp,
        });
        Some(out)
    }

    /// Reflector SEP-40 extension `twap`: true time-weighted average over up to `records` recent
    /// fresh guarded snapshots (newest-first from `prices()`). Falls back to arithmetic mean only
    /// when timestamps are identical (`total_dt == 0`).
    pub fn twap(env: Env, asset: Asset, records: u32) -> Option<i128> {
        let items = Self::prices(env, asset, records)?;
        let count = items.len();
        if count == 0 {
            return None;
        }
        if count == 1 {
            return items.get(0).map(|p| p.price);
        }
        let mut weighted_sum: i128 = 0;
        let mut total_dt: i128 = 0;
        for i in 0..(count - 1) {
            let newer = items.get(i)?;
            let older = items.get(i + 1)?;
            let dt = newer.timestamp.saturating_sub(older.timestamp) as i128;
            if dt > 0 {
                let term = older.price.checked_mul(dt)?;
                weighted_sum = weighted_sum.checked_add(term)?;
                total_dt = total_dt.checked_add(dt)?;
            }
        }
        if total_dt > 0 {
            return weighted_sum.checked_div(total_dt);
        }
        let mut sum: i128 = 0;
        for rec in items.iter() {
            sum = sum.checked_add(rec.price)?;
        }
        sum.checked_div(count as i128)
    }

    /// Reflector SEP-40 extension `x_last_price`: cross-rate price of `base_asset` denominated
    /// in `quote_asset` at the contract's `decimals()`, using checked 256-bit arithmetic.
    pub fn x_last_price(env: Env, base_asset: Asset, quote_asset: Asset) -> Option<PriceData> {
        let b = Self::lastprice(env.clone(), base_asset)?;
        let q = Self::lastprice(env.clone(), quote_asset)?;
        if b.price <= 0 || q.price <= 0 {
            return None;
        }
        let scale = 10i128.checked_pow(Self::decimals(env.clone()))?;
        let rate = I256::from_i128(&env, b.price)
            .mul(&I256::from_i128(&env, scale))
            .div(&I256::from_i128(&env, q.price))
            .to_i128()?;
        let timestamp = if b.timestamp < q.timestamp {
            b.timestamp
        } else {
            q.timestamp
        };
        Some(PriceData {
            price: rate,
            timestamp,
        })
    }

    // -------------------------------------------------------------------------
    // PulseGuard Forensic & Security API
    // -------------------------------------------------------------------------

    /// Evaluates all configured upstream oracles live and returns the complete `GuardedQuote`.
    pub fn guarded_quote(env: Env, asset: Asset) -> Result<GuardedQuote, PulseError> {
        if Self::is_paused(env.clone()) {
            return Err(PulseError::ContractPaused);
        }
        let cfg = read_asset_config(&env, &asset)?;
        let out_decimals = Self::decimals(env.clone());
        let readings = fetch_all_readings(&env, &cfg, out_decimals);
        let now = env.ledger().timestamp();
        Ok(evaluate_readings(
            &env,
            readings,
            now,
            &cfg.policy,
            out_decimals,
        ))
    }

    /// Permissionless keeper/verification call: evaluates live oracles, persists a guarded snapshot
    /// into bounded `Persistent` history (if healthy), and emits `QuoteRecorded` or `CircuitTripped`.
    pub fn record_quote(env: Env, asset: Asset) -> Result<GuardedQuote, PulseError> {
        let quote = Self::guarded_quote(env.clone(), asset.clone())?;
        if quote.circuit_open {
            CircuitTripped {
                asset,
                reason: quote.trip_reason.clone(),
                healthy_count: quote.healthy_count,
                configured_count: quote.configured_count,
                spread_bps: quote.spread_bps,
            }
            .publish(&env);
            return Ok(quote);
        }

        let history_key = DataKey::PriceHistory(asset.clone());
        let mut history: Vec<PriceData> = env
            .storage()
            .persistent()
            .get(&history_key)
            .unwrap_or_else(|| Vec::new(&env));

        let pd = PriceData {
            price: quote.price,
            timestamp: quote.timestamp,
        };
        let resolution = Self::resolution(env.clone()) as u64;
        let len = history.len();
        let same_or_older_bucket = if len > 0 {
            history
                .get(len - 1)
                .map(|last| last.timestamp / resolution >= pd.timestamp / resolution)
                .unwrap_or(false)
        } else {
            false
        };
        if same_or_older_bucket {
            let should_replace = history
                .get(len - 1)
                .map(|last| should_overwrite_history_bucket(last.timestamp, pd.timestamp))
                .unwrap_or(true);
            if should_replace {
                history.set(len - 1, pd);
            }
        } else {
            if len >= MAX_HISTORY_RECORDS {
                let mut trimmed: Vec<PriceData> = Vec::new(&env);
                for i in 1..len {
                    if let Some(item) = history.get(i) {
                        trimmed.push_back(item);
                    }
                }
                history = trimmed;
            }
            history.push_back(pd);
        }
        env.storage().persistent().set(&history_key, &history);
        env.storage()
            .persistent()
            .extend_ttl(&history_key, TTL_THRESHOLD, TTL_EXTEND_TO);

        QuoteRecorded {
            asset,
            price: quote.price,
            timestamp: quote.timestamp,
            spread_bps: quote.spread_bps,
            healthy_count: quote.healthy_count,
        }
        .publish(&env);

        Ok(quote)
    }

    /// Pure read-only attack simulator: reads LIVE upstream oracles, injects a spoofed price or
    /// staleness override on `source_idx` (e.g. replaying the 100x YieldBlox thin-DEX spike), and
    /// runs the exact on-chain circuit breaker without mutating state.
    pub fn simulate_attack(
        env: Env,
        asset: Asset,
        source_idx: u32,
        spoofed_price: i128,
        spoofed_age_secs: u64,
    ) -> Result<GuardedQuote, PulseError> {
        let cfg = read_asset_config(&env, &asset)?;
        if source_idx >= cfg.sources.len() {
            return Err(PulseError::InvalidSourceIndex);
        }
        let out_decimals = Self::decimals(env.clone());
        let live_readings = fetch_all_readings(&env, &cfg, out_decimals);
        let now = env.ledger().timestamp();

        let mut modified: Vec<SourceReading> = Vec::new(&env);
        for i in 0..live_readings.len() {
            let mut r = live_readings.get(i).unwrap();
            if i == source_idx {
                r.raw_price = spoofed_price;
                r.normalized_price = spoofed_price;
                r.timestamp = now.saturating_sub(spoofed_age_secs);
                r.status = SourceStatus::Healthy;
            }
            modified.push_back(r);
        }
        Ok(evaluate_readings(
            &env,
            modified,
            now,
            &cfg.policy,
            out_decimals,
        ))
    }

    /// Pure read-only multi-oracle attack simulator: injects multiple spoofed prices or
    /// staleness overrides in a single call (e.g. simulating a 2-oracle quorum loss) without
    /// mutating state.
    pub fn simulate_multi_attack(
        env: Env,
        asset: Asset,
        overrides: Vec<AttackOverride>,
    ) -> Result<GuardedQuote, PulseError> {
        let cfg = read_asset_config(&env, &asset)?;
        let src_len = cfg.sources.len();
        for ov in overrides.iter() {
            if ov.source_idx >= src_len {
                return Err(PulseError::InvalidSourceIndex);
            }
        }
        let out_decimals = Self::decimals(env.clone());
        let live_readings = fetch_all_readings(&env, &cfg, out_decimals);
        let now = env.ledger().timestamp();

        let mut modified: Vec<SourceReading> = Vec::new(&env);
        for i in 0..live_readings.len() {
            let mut r = live_readings.get(i).unwrap();
            for ov in overrides.iter() {
                if ov.source_idx == i {
                    r.raw_price = ov.spoofed_price;
                    r.normalized_price = ov.spoofed_price;
                    r.timestamp = now.saturating_sub(ov.spoofed_age_secs);
                    r.status = SourceStatus::Healthy;
                }
            }
            modified.push_back(r);
        }
        Ok(evaluate_readings(
            &env,
            modified,
            now,
            &cfg.policy,
            out_decimals,
        ))
    }

    /// Returns the stored configuration for an asset.
    pub fn get_config(env: Env, asset: Asset) -> Result<AssetConfig, PulseError> {
        read_asset_config(&env, &asset)
    }

    /// Returns true if the global pause kill-switch is active.
    pub fn is_paused(env: Env) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::Paused)
            .unwrap_or(false)
    }

    /// Returns the current admin address.
    pub fn admin(env: Env) -> Result<Address, PulseError> {
        env.storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(PulseError::NotInitialized)
    }
}
