#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, contractmeta, contracttype, vec, Address, Env, IntoVal,
    Symbol, Val, Vec, I256,
};

contractmeta!(key = "version", val = "0.2.0");
contractmeta!(
    key = "source_repo",
    val = "https://github.com/NunaLabsDev/pulseguard"
);

const TTL_THRESHOLD: u32 = 241_920;
const TTL_EXTEND_TO: u32 = 518_400;
const COLLATERAL_DECIMALS: u32 = 7;
const BPS_DENOM: i128 = 10_000;

/// Standard SEP-40 Asset enum matching PulseGuard & Blend v2.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Asset {
    Stellar(Address),
    Other(Symbol),
}

/// Standard SEP-40 PriceData record.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PriceData {
    pub price: i128,
    pub timestamp: u64,
}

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

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemoConfig {
    pub oracle: Address,
    pub collateral_token: Address,
    pub max_ltv_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BorrowEvaluation {
    pub collateral_token: Address,
    pub collateral_amount: i128,
    pub oracle_price: i128,
    pub price_decimals: u32,
    pub collateral_value_usd: i128,
    pub max_borrow_usd: i128,
    pub max_ltv_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct YieldBloxComparison {
    pub collateral_amount: i128,
    pub spoofed_price: i128,
    pub guarded_price: i128,
    pub price_decimals: u32,
    pub circuit_open: bool,
    pub trip_reason: Symbol,
    pub unguarded_max_borrow_usd: i128,
    pub guarded_max_borrow_usd: i128,
    pub exploit_prevented_usd: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DataKey {
    Config,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum LendingDemoError {
    NotInitialized = 1,
    InvalidConfig = 2,
    InvalidAmount = 3,
    OracleCircuitOpen = 4,
    OracleCallFailed = 5,
    MathOverflow = 6,
}

#[contract]
pub struct GuardedLendingConsumer;

fn read_config(env: &Env) -> Result<DemoConfig, LendingDemoError> {
    let cfg: DemoConfig = env
        .storage()
        .instance()
        .get(&DataKey::Config)
        .ok_or(LendingDemoError::NotInitialized)?;
    env.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
    Ok(cfg)
}

fn usd_value(env: &Env, collateral_amount: i128, price: i128) -> Result<i128, LendingDemoError> {
    if collateral_amount <= 0 || price <= 0 {
        return Err(LendingDemoError::InvalidAmount);
    }
    let scale = 10i128
        .checked_pow(COLLATERAL_DECIMALS)
        .ok_or(LendingDemoError::MathOverflow)?;
    I256::from_i128(env, collateral_amount)
        .mul(&I256::from_i128(env, price))
        .div(&I256::from_i128(env, scale))
        .to_i128()
        .ok_or(LendingDemoError::MathOverflow)
}

fn max_borrow(
    env: &Env,
    collateral_value_usd: i128,
    max_ltv_bps: u32,
) -> Result<i128, LendingDemoError> {
    I256::from_i128(env, collateral_value_usd)
        .mul(&I256::from_i128(env, max_ltv_bps as i128))
        .div(&I256::from_i128(env, BPS_DENOM))
        .to_i128()
        .ok_or(LendingDemoError::MathOverflow)
}

#[contractimpl]
impl GuardedLendingConsumer {
    /// Initializes a minimal Blend v2-style lending consumer backed by a SEP-40 `Asset::Stellar(SAC)` feed.
    pub fn __constructor(
        env: Env,
        oracle: Address,
        collateral_token: Address,
        max_ltv_bps: u32,
    ) -> Result<(), LendingDemoError> {
        if max_ltv_bps == 0 || max_ltv_bps > 9_500 {
            return Err(LendingDemoError::InvalidConfig);
        }
        let cfg = DemoConfig {
            oracle,
            collateral_token,
            max_ltv_bps,
        };
        env.storage().instance().set(&DataKey::Config, &cfg);
        env.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
        Ok(())
    }

    pub fn get_config(env: Env) -> Result<DemoConfig, LendingDemoError> {
        read_config(&env)
    }

    /// Evaluates borrowing power using standard SEP-40 `lastprice(Asset::Stellar(collateral_token))`.
    /// Fails closed with `OracleCircuitOpen` when PulseGuard trips its circuit breaker.
    pub fn check_borrow_power(
        env: Env,
        collateral_amount: i128,
    ) -> Result<BorrowEvaluation, LendingDemoError> {
        if collateral_amount <= 0 {
            return Err(LendingDemoError::InvalidAmount);
        }
        let cfg = read_config(&env)?;
        let dec_call = env.try_invoke_contract::<u32, soroban_sdk::InvokeError>(
            &cfg.oracle,
            &Symbol::new(&env, "decimals"),
            vec![&env],
        );
        let price_decimals = match dec_call {
            Ok(Ok(d)) => d,
            _ => return Err(LendingDemoError::OracleCallFailed),
        };

        let asset = Asset::Stellar(cfg.collateral_token.clone());
        let args: Vec<Val> = vec![&env, asset.into_val(&env)];
        let call = env.try_invoke_contract::<Option<PriceData>, soroban_sdk::InvokeError>(
            &cfg.oracle,
            &Symbol::new(&env, "lastprice"),
            args,
        );
        let pd = match call {
            Ok(Ok(Some(data))) if data.price > 0 => data,
            Ok(Ok(None)) => return Err(LendingDemoError::OracleCircuitOpen),
            _ => return Err(LendingDemoError::OracleCallFailed),
        };

        let collateral_value_usd = usd_value(&env, collateral_amount, pd.price)?;
        let max_borrow_usd = max_borrow(&env, collateral_value_usd, cfg.max_ltv_bps)?;

        Ok(BorrowEvaluation {
            collateral_token: cfg.collateral_token,
            collateral_amount,
            oracle_price: pd.price,
            price_decimals,
            collateral_value_usd,
            max_borrow_usd,
            max_ltv_bps: cfg.max_ltv_bps,
        })
    }

    /// Replays a single-source YieldBlox-style spike on `source_idx = 2` against PulseGuard's live
    /// feeds and compares unguarded single-oracle borrow power vs PulseGuard-protected borrow power.
    pub fn simulate_yieldblox_comparison(
        env: Env,
        collateral_amount: i128,
        spoofed_price: i128,
    ) -> Result<YieldBloxComparison, LendingDemoError> {
        if collateral_amount <= 0 || spoofed_price <= 0 {
            return Err(LendingDemoError::InvalidAmount);
        }
        let cfg = read_config(&env)?;
        let asset = Asset::Stellar(cfg.collateral_token);
        let args: Vec<Val> = vec![
            &env,
            asset.into_val(&env),
            2u32.into_val(&env),
            spoofed_price.into_val(&env),
            5u64.into_val(&env),
        ];
        let quote: GuardedQuote =
            env.invoke_contract(&cfg.oracle, &Symbol::new(&env, "simulate_attack"), args);

        let unguarded_val = usd_value(&env, collateral_amount, spoofed_price)?;
        let unguarded_max_borrow_usd = max_borrow(&env, unguarded_val, cfg.max_ltv_bps)?;

        let guarded_max_borrow_usd = if quote.circuit_open || quote.price <= 0 {
            0
        } else {
            let guarded_val = usd_value(&env, collateral_amount, quote.price)?;
            max_borrow(&env, guarded_val, cfg.max_ltv_bps)?
        };

        let exploit_prevented_usd = unguarded_max_borrow_usd.saturating_sub(guarded_max_borrow_usd);

        Ok(YieldBloxComparison {
            collateral_amount,
            spoofed_price,
            guarded_price: quote.price,
            price_decimals: quote.decimals,
            circuit_open: quote.circuit_open,
            trip_reason: quote.trip_reason,
            unguarded_max_borrow_usd,
            guarded_max_borrow_usd,
            exploit_prevented_usd,
        })
    }
}

#[cfg(test)]
mod test {
    extern crate std;

    use super::{GuardedLendingConsumer, GuardedLendingConsumerClient};
    use pulseguard::adapters::RedStonePriceData;
    use pulseguard::types::{
        Asset as PgAsset, AssetPolicy, AttackOverride, OracleSource, PriceData as PgPriceData,
        SourceKind,
    };
    use pulseguard::{PulseGuardContract, PulseGuardContractClient};
    use soroban_sdk::{
        contract, contractimpl, symbol_short,
        testutils::{Address as _, Ledger},
        vec, Address, Env, String, U256,
    };

    #[contract]
    pub struct MockRedStone;

    #[contractimpl]
    impl MockRedStone {
        pub fn set_price(env: Env, price: u128, ts_ms: u64) {
            env.storage().instance().set(&symbol_short!("P"), &price);
            env.storage().instance().set(&symbol_short!("T"), &ts_ms);
        }

        pub fn read_price_data_for_feed(env: Env, _feed_id: String) -> RedStonePriceData {
            let price: u128 = env.storage().instance().get(&symbol_short!("P")).unwrap();
            let ts: u64 = env.storage().instance().get(&symbol_short!("T")).unwrap();
            RedStonePriceData {
                package_timestamp: ts,
                price: U256::from_u128(&env, price),
                write_timestamp: ts,
            }
        }
    }

    #[contract]
    pub struct MockSep40;

    #[contractimpl]
    impl MockSep40 {
        pub fn set_price(env: Env, price: i128, ts: u64) {
            env.storage().instance().set(&symbol_short!("P"), &price);
            env.storage().instance().set(&symbol_short!("T"), &ts);
        }

        pub fn lastprice(env: Env, _asset: PgAsset) -> Option<PgPriceData> {
            let price: i128 = env.storage().instance().get(&symbol_short!("P")).unwrap();
            let timestamp: u64 = env.storage().instance().get(&symbol_short!("T")).unwrap();
            Some(PgPriceData { price, timestamp })
        }
    }

    fn setup(
        env: &Env,
    ) -> (
        PulseGuardContractClient<'_>,
        GuardedLendingConsumerClient<'_>,
        Address,
    ) {
        env.mock_all_auths();
        env.ledger().with_mut(|li| {
            li.timestamp = 1_797_630_000;
        });

        let admin = Address::generate(env);
        let sac = Address::generate(env);
        let o1 = env.register(MockRedStone, ());
        let o2 = env.register(MockRedStone, ());
        let o3 = env.register(MockSep40, ());

        let now = env.ledger().timestamp();
        MockRedStoneClient::new(env, &o1).set_price(&100_000_000u128, &(now * 1_000));
        MockRedStoneClient::new(env, &o2).set_price(&100_100_000u128, &(now * 1_000));
        MockSep40Client::new(env, &o3).set_price(&100_000_000_000_000i128, &now);

        let pg_id = env.register(
            PulseGuardContract,
            (
                &admin,
                &PgAsset::Other(symbol_short!("USD")),
                &14u32,
                &300u32,
            ),
        );
        let pg = PulseGuardContractClient::new(env, &pg_id);

        let sources = vec![
            env,
            OracleSource {
                contract: o1,
                kind: SourceKind::RedStoneMulti(String::from_str(env, "USDC")),
                source_decimals: 8,
                label: symbol_short!("RS1"),
            },
            OracleSource {
                contract: o2,
                kind: SourceKind::RedStoneMulti(String::from_str(env, "USDC")),
                source_decimals: 8,
                label: symbol_short!("RS2"),
            },
            OracleSource {
                contract: o3,
                kind: SourceKind::Sep40(PgAsset::Other(symbol_short!("USDC"))),
                source_decimals: 14,
                label: symbol_short!("REFL"),
            },
        ];
        let policy = AssetPolicy {
            max_staleness_secs: 600,
            max_deviation_bps: 200,
            min_quorum: 2,
            min_price: 90_000_000_000_000,
            max_price: 110_000_000_000_000,
        };
        pg.register_asset(&PgAsset::Stellar(sac.clone()), &sources, &policy);

        let demo_id = env.register(GuardedLendingConsumer, (&pg_id, &sac, &7500u32));
        let demo = GuardedLendingConsumerClient::new(env, &demo_id);
        (pg, demo, sac)
    }

    #[test]
    fn blend_style_stellar_sac_borrow_and_yieldblox_spike() {
        let env = Env::default();
        let (_pg, demo, _sac) = setup(&env);

        // 1,000,000 USDC collateral (7 decimals) at $1.00 -> 750,000 USD max borrow (14 dec)
        let eval = demo.check_borrow_power(&10_000_000_000_000i128);
        assert_eq!(eval.price_decimals, 14);
        assert_eq!(eval.oracle_price, 100_000_000_000_000);
        assert_eq!(eval.max_borrow_usd, 75_000_000_000_000_000_000);

        // Replay 100x YieldBlox spike ($100.00) on source 2: unguarded = $75M, guarded = $750k
        let cmp = demo
            .simulate_yieldblox_comparison(&10_000_000_000_000i128, &10_000_000_000_000_000i128);
        assert!(!cmp.circuit_open);
        assert!(cmp.exploit_prevented_usd > 74_000_000 * 100_000_000_000_000);
    }

    #[test]
    fn fails_closed_when_quorum_lost() {
        let env = Env::default();
        let (pg, demo, sac) = setup(&env);

        // Verify multi-attack simulation reports circuit_open == true when 2 of 3 feeds spoof
        let multi = pg.simulate_multi_attack(
            &PgAsset::Stellar(sac.clone()),
            &vec![
                &env,
                AttackOverride {
                    source_idx: 0,
                    spoofed_price: 50_000_000_000_000,
                    spoofed_age_secs: 5,
                },
                AttackOverride {
                    source_idx: 2,
                    spoofed_price: 10_000_000_000_000_000,
                    spoofed_age_secs: 5,
                },
            ],
        );
        assert!(multi.circuit_open);

        // Global pause trips live lastprice -> check_borrow_power fails closed
        pg.set_paused(&true);
        let res = demo.try_check_borrow_power(&10_000_000_000_000i128);
        assert!(res.is_err());
    }
}
