use soroban_sdk::{contracterror, contracttype, Address, BytesN, String, Symbol, Vec};

/// Standard SEP-40 Asset identifier (wire-compatible with Reflector, Blend v2.1, Templar, DeFindex).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Asset {
    Stellar(Address),
    Other(Symbol),
}

/// Standard SEP-40 PriceData record returned by `lastprice`, `price`, and `prices`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

/// Upstream oracle protocol adapter discriminator.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceKind {
    /// Chainlink Data Feeds global proxy (`latest_round(data_id, decimals)` -> `Round`).
    ChainlinkProxy(BytesN<32>),
    /// RedStone Multi-Feed adapter (`read_price_data_for_feed(feed_id)` -> `RedStonePriceData` in ms).
    RedStoneMulti(String),
    /// Native SEP-40 oracle contract (e.g. Reflector External/DEX or another PulseGuard).
    Sep40(Asset),
}

/// Single upstream oracle source registered for an asset.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OracleSource {
    pub contract: Address,
    pub kind: SourceKind,
    /// Decimal precision returned by the upstream source (e.g. 8 for Chainlink/RedStone, 14 for Reflector).
    pub source_decimals: u32,
    /// Short human-readable identifier (e.g. `CLINK`, `RSTONE`, `REFL`).
    pub label: Symbol,
}

/// Per-asset circuit-breaker and validation policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetPolicy {
    /// Maximum acceptable age of an upstream reading in seconds relative to ledger timestamp.
    pub max_staleness_secs: u64,
    /// Maximum allowed deviation in basis points (100 = 1%, 250 = 2.5%) from the median and across healthy feeds.
    pub max_deviation_bps: u32,
    /// Minimum number of healthy agreeing sources required to keep the circuit closed.
    pub min_quorum: u32,
    /// Optional hard lower price bound in contract output decimals (`0` disables lower bound).
    pub min_price: i128,
    /// Optional hard upper price bound in contract output decimals (`0` disables upper bound).
    pub max_price: i128,
}

/// Full configuration stored per registered asset.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetConfig {
    pub asset: Asset,
    pub sources: Vec<OracleSource>,
    pub policy: AssetPolicy,
}

/// Evaluation verdict for an individual upstream oracle reading.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceStatus {
    Healthy,
    Unavailable,
    NonPositive,
    Stale,
    OutOfBounds,
    Outlier,
}

/// Forensic reading returned inside `GuardedQuote`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceReading {
    pub label: Symbol,
    pub contract: Address,
    pub raw_price: i128,
    pub normalized_price: i128,
    pub timestamp: u64,
    pub age_secs: u64,
    pub status: SourceStatus,
}

/// Full guarded aggregation output with circuit-breaker state and per-source telemetry.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuardedQuote {
    pub price: i128,
    pub timestamp: u64,
    pub decimals: u32,
    pub spread_bps: u32,
    pub healthy_count: u32,
    pub configured_count: u32,
    pub circuit_open: bool,
    pub trip_reason: Symbol,
    pub readings: Vec<SourceReading>,
}

/// Override specification for multi-oracle attack simulations (`simulate_multi_attack`).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttackOverride {
    pub source_idx: u32,
    pub spoofed_price: i128,
    pub spoofed_age_secs: u64,
}

/// Typed storage keys (Persistent for per-asset configs & history, Instance for singleton settings).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Admin,
    PendingAdmin,
    Paused,
    Decimals,
    Resolution,
    BaseAsset,
    AssetList,
    AssetConfig(Asset),
    PriceHistory(Asset),
}

/// Contract error codes.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum PulseError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    Unauthorized = 3,
    ContractPaused = 4,
    AssetNotFound = 5,
    InvalidConfig = 6,
    TooManySources = 7,
    InvalidSourceIndex = 8,
    CircuitOpen = 9,
}
