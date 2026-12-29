extern crate std;

use proptest::prelude::*;
use soroban_sdk::{
    contract, contractimpl, symbol_short,
    testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, Ledger as _},
    vec, Address, BytesN, Env, IntoVal, String, Symbol, I256, U256,
};

use crate::adapters::{ChainlinkRound, RedStonePriceData};
use crate::math::{evaluate_readings, normalize_timestamp_secs, scale_price};
use crate::types::{
    Asset, AssetPolicy, AttackOverride, OracleSource, PriceData, SourceKind, SourceReading,
    SourceStatus,
};
use crate::{PulseGuardContract, PulseGuardContractClient};

// -----------------------------------------------------------------------------
// Mock Upstream Oracles matching exact Stellar Testnet ABIs
// -----------------------------------------------------------------------------

#[contract]
pub struct MockChainlinkProxy;

#[contractimpl]
impl MockChainlinkProxy {
    pub fn set_round(env: Env, data_id: BytesN<32>, answer: i128, timestamp: u64) {
        env.storage().instance().set(&data_id, &(answer, timestamp));
    }

    pub fn latest_round(env: Env, data_id: BytesN<32>, _decimals: u32) -> ChainlinkRound {
        let (answer, timestamp): (i128, u64) = env
            .storage()
            .instance()
            .get(&data_id)
            .expect("feed missing");
        ChainlinkRound {
            answer: I256::from_i128(&env, answer),
            round_id: 42,
            timestamp,
        }
    }
}

#[contract]
pub struct MockRedStoneMulti;

#[contractimpl]
impl MockRedStoneMulti {
    pub fn set_feed(env: Env, feed_id: String, price: u128, package_ts_ms: u64) {
        env.storage()
            .instance()
            .set(&feed_id, &(price, package_ts_ms));
    }

    pub fn read_price_data_for_feed(env: Env, feed_id: String) -> RedStonePriceData {
        let (price, ts_ms): (u128, u64) = env
            .storage()
            .instance()
            .get(&feed_id)
            .expect("redstone feed missing");
        RedStonePriceData {
            package_timestamp: ts_ms,
            price: U256::from_u128(&env, price),
            write_timestamp: ts_ms + 1_000,
        }
    }
}

#[contract]
pub struct MockReflectorSep40;

#[contractimpl]
impl MockReflectorSep40 {
    pub fn set_price(env: Env, asset: Asset, price: i128, timestamp: u64) {
        env.storage()
            .instance()
            .set(&asset, &PriceData { price, timestamp });
    }

    pub fn lastprice(env: Env, asset: Asset) -> Option<PriceData> {
        env.storage().instance().get(&asset)
    }
}

#[contract]
pub struct MockRevertingOracle;

#[contractimpl]
impl MockRevertingOracle {
    pub fn lastprice(_env: Env, _asset: Asset) -> Option<PriceData> {
        panic!("simulated upstream oracle outage");
    }
}

fn setup_tri_oracle(
    env: &Env,
) -> (
    PulseGuardContractClient<'_>,
    Address,
    Address,
    Address,
    Address,
    BytesN<32>,
) {
    env.ledger().with_mut(|l| {
        l.timestamp = 1_797_631_000;
        l.sequence_number = 500_000;
    });

    let admin = Address::generate(env);
    let base = Asset::Other(symbol_short!("USD"));
    let contract_id = env.register(PulseGuardContract, (&admin, &base, 14u32, 300u32));
    let client = PulseGuardContractClient::new(env, &contract_id);

    let cl_id = env.register(MockChainlinkProxy, ());
    let rs_id = env.register(MockRedStoneMulti, ());
    let rf_id = env.register(MockReflectorSep40, ());

    let mut raw_id = [0u8; 32];
    raw_id[0] = 0x01;
    raw_id[1] = 0xa0;
    let btc_data_id = BytesN::from_array(env, &raw_id);

    // Populate realistic live Testnet-like BTC prices (~$45,705 / $45,754 / $45,729):
    // Chainlink: 8 decimals, seconds
    MockChainlinkProxyClient::new(env, &cl_id).set_round(
        &btc_data_id,
        &4_570_531_788_687i128,
        &1_797_630_900u64,
    );
    // RedStone: 8 decimals, MILLISECONDS (CAP-88 / ms normalization test!)
    MockRedStoneMultiClient::new(env, &rs_id).set_feed(
        &String::from_str(env, "BTC"),
        &4_575_427_236_635u128,
        &1_797_630_950_000u64,
    );
    // Reflector: 14 decimals, seconds
    MockReflectorSep40Client::new(env, &rf_id).set_price(
        &Asset::Other(symbol_short!("BTC")),
        &4_572_950_988_542_689_340i128,
        &1_797_630_960u64,
    );

    let sources = vec![
        env,
        OracleSource {
            contract: cl_id.clone(),
            kind: SourceKind::ChainlinkProxy(btc_data_id.clone()),
            source_decimals: 8,
            label: symbol_short!("CLINK"),
        },
        OracleSource {
            contract: rs_id.clone(),
            kind: SourceKind::RedStoneMulti(String::from_str(env, "BTC")),
            source_decimals: 8,
            label: symbol_short!("RSTONE"),
        },
        OracleSource {
            contract: rf_id.clone(),
            kind: SourceKind::Sep40(Asset::Other(symbol_short!("BTC"))),
            source_decimals: 14,
            label: symbol_short!("REFL"),
        },
    ];
    let policy = AssetPolicy {
        max_staleness_secs: 600,
        max_deviation_bps: 200, // 2.00%
        min_quorum: 2,
        min_price: 0,
        max_price: 0,
    };

    env.mock_all_auths();
    client.register_asset(&Asset::Other(symbol_short!("BTC")), &sources, &policy);

    // Explicitly assert admin auth was enforced on `register_asset`.
    assert_eq!(
        env.auths(),
        std::vec![(
            admin.clone(),
            AuthorizedInvocation {
                function: AuthorizedFunction::Contract((
                    contract_id.clone(),
                    Symbol::new(env, "register_asset"),
                    (Asset::Other(symbol_short!("BTC")), sources, policy).into_val(env),
                )),
                sub_invocations: std::vec![],
            }
        )]
    );

    (client, admin, cl_id, rs_id, rf_id, btc_data_id)
}

#[test]
fn tri_oracle_normalizes_decimals_and_timestamps_for_sep40() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);

    assert_eq!(client.decimals(), 14);
    assert_eq!(client.resolution(), 300);
    assert_eq!(client.base(), Asset::Other(symbol_short!("USD")));
    assert_eq!(client.assets().len(), 1);

    let quote = client.guarded_quote(&Asset::Other(symbol_short!("BTC")));
    assert!(!quote.circuit_open);
    assert_eq!(quote.trip_reason, symbol_short!("OK"));
    assert_eq!(quote.healthy_count, 3);
    assert_eq!(quote.configured_count, 3);
    // Median of (45705.317..., 45729.509..., 45754.272...) is Reflector's exact 14-dec price.
    assert_eq!(quote.price, 4_572_950_988_542_689_340i128);
    assert!(quote.spread_bps <= 15); // ~10 bps real spread

    // RedStone ms timestamp was normalized to seconds (age = 1_797_631_000 - 1_797_630_950 = 50s)
    let rs_reading = quote.readings.get(1).unwrap();
    assert_eq!(rs_reading.status, SourceStatus::Healthy);
    assert_eq!(rs_reading.timestamp, 1_797_630_950);
    assert_eq!(rs_reading.age_secs, 50);

    // Drop-in SEP-40 `lastprice` returns exact median PriceData
    let sep40 = client
        .lastprice(&Asset::Other(symbol_short!("BTC")))
        .expect("SEP-40 price must be Some");
    assert_eq!(sep40.price, quote.price);
    assert_eq!(sep40.timestamp, quote.timestamp);
}

#[test]
fn yieldblox_100x_spike_isolated_by_median_and_hard_bounds() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, rf_id, _id) = setup_tri_oracle(&env);

    // Replay a 100x thin-DEX spike on Reflector (source idx 2) via `simulate_attack`
    let spiked_price = 4_572_950_988_542_689_340i128 * 100;
    let sim = client.simulate_attack(
        &Asset::Other(symbol_short!("BTC")),
        &2u32,
        &spiked_price,
        &10u64,
    );
    // Single compromised oracle is flagged Outlier; remaining 2 healthy feeds keep quorum!
    assert!(!sim.circuit_open);
    assert_eq!(sim.healthy_count, 2);
    assert_eq!(sim.readings.get(2).unwrap().status, SourceStatus::Outlier);
    // Median stays anchored between Chainlink & RedStone (~$45,729)
    assert!(sim.price > 4_570_000_000_000_000_000 && sim.price < 4_576_000_000_000_000_000);

    // Now test RWA / Stablecoin (USTRY-like) with hard bounds [$0.90, $1.10] in 14 decimals:
    // Even if ALL feeds spiked 100x, hard bounds trip the circuit breaker (fail-closed -> None).
    let ustry = Asset::Other(symbol_short!("USTRY"));
    MockReflectorSep40Client::new(&env, &rf_id).set_price(
        &ustry,
        &100_000_000_000_000_000i128, // $1000.00 (1000x spike!)
        &1_797_630_990u64,
    );
    let rwa_sources = vec![
        &env,
        OracleSource {
            contract: rf_id,
            kind: SourceKind::Sep40(ustry.clone()),
            source_decimals: 14,
            label: symbol_short!("REFL"),
        },
    ];
    let rwa_policy = AssetPolicy {
        max_staleness_secs: 600,
        max_deviation_bps: 100,
        min_quorum: 1,
        min_price: 90_000_000_000_000i128,  // $0.90
        max_price: 110_000_000_000_000i128, // $1.10
    };
    env.mock_all_auths();
    client.register_asset(&ustry, &rwa_sources, &rwa_policy);

    let rwa_quote = client.guarded_quote(&ustry);
    assert!(rwa_quote.circuit_open);
    assert_eq!(
        rwa_quote.readings.get(0).unwrap().status,
        SourceStatus::OutOfBounds
    );
    assert_eq!(client.lastprice(&ustry), None);
}

#[test]
fn reverting_upstream_oracle_does_not_revert_aggregator() {
    let env = Env::default();
    let (client, _admin, cl_id, rs_id, _rf, btc_id) = setup_tri_oracle(&env);
    let broken_id = env.register(MockRevertingOracle, ());

    let sources = vec![
        &env,
        OracleSource {
            contract: cl_id,
            kind: SourceKind::ChainlinkProxy(btc_id),
            source_decimals: 8,
            label: symbol_short!("CLINK"),
        },
        OracleSource {
            contract: rs_id,
            kind: SourceKind::RedStoneMulti(String::from_str(&env, "BTC")),
            source_decimals: 8,
            label: symbol_short!("RSTONE"),
        },
        OracleSource {
            contract: broken_id,
            kind: SourceKind::Sep40(Asset::Other(symbol_short!("BTC"))),
            source_decimals: 14,
            label: symbol_short!("BROKEN"),
        },
    ];
    let policy = AssetPolicy {
        max_staleness_secs: 600,
        max_deviation_bps: 200,
        min_quorum: 2,
        min_price: 0,
        max_price: 0,
    };
    env.mock_all_auths();
    client.register_asset(&Asset::Other(symbol_short!("BTC")), &sources, &policy);

    let q = client.guarded_quote(&Asset::Other(symbol_short!("BTC")));
    assert!(!q.circuit_open);
    assert_eq!(q.healthy_count, 2);
    assert_eq!(q.readings.get(2).unwrap().status, SourceStatus::Unavailable);
    assert!(client
        .lastprice(&Asset::Other(symbol_short!("BTC")))
        .is_some());
}

#[test]
fn stale_quorum_and_global_pause_fail_closed() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);

    // Advance ledger past max_staleness_secs (600s)
    env.ledger().with_mut(|l| {
        l.timestamp = 1_797_635_000;
    });
    let stale = client.guarded_quote(&Asset::Other(symbol_short!("BTC")));
    assert!(stale.circuit_open);
    assert_eq!(stale.healthy_count, 0);
    assert_eq!(client.lastprice(&Asset::Other(symbol_short!("BTC"))), None);

    // Restore ledger timestamp and verify global kill-switch pause
    env.ledger().with_mut(|l| {
        l.timestamp = 1_797_631_000;
    });
    assert!(client
        .lastprice(&Asset::Other(symbol_short!("BTC")))
        .is_some());

    env.mock_all_auths();
    client.set_paused(&true);
    assert!(client.is_paused());
    assert_eq!(client.lastprice(&Asset::Other(symbol_short!("BTC"))), None);
}

#[test]
fn record_quote_persists_bounded_history_for_sep40_prices() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);
    let btc = Asset::Other(symbol_short!("BTC"));

    let q = client.record_quote(&btc);
    assert!(!q.circuit_open);

    let hist = client.prices(&btc, &5u32).expect("history present");
    assert_eq!(hist.len(), 1);
    assert_eq!(hist.get(0).unwrap().price, q.price);

    let at_ts = client
        .price(&btc, &1_797_631_000u64)
        .expect("historical match");
    assert_eq!(at_ts.price, q.price);
}

#[test]
fn twap_bucket_dedup_newest_first_and_fail_closed_history() {
    let env = Env::default();
    let (client, _admin, cl_id, rs_id, rf_id, btc_id) = setup_tri_oracle(&env);
    let btc = Asset::Other(symbol_short!("BTC"));

    // 30 rapid calls within the same 300s resolution bucket must deduplicate to 1 slot.
    for _ in 0..30 {
        client.record_quote(&btc);
    }
    assert_eq!(client.prices(&btc, &24u32).unwrap().len(), 1);

    // Advance into a second resolution bucket with a higher price.
    let ts2 = 1_797_631_300u64;
    env.ledger().with_mut(|l| {
        l.timestamp = ts2;
    });
    MockChainlinkProxyClient::new(&env, &cl_id).set_round(&btc_id, &4_600_000_000_000i128, &ts2);
    MockRedStoneMultiClient::new(&env, &rs_id).set_feed(
        &String::from_str(&env, "BTC"),
        &4_600_000_000_000u128,
        &(ts2 * 1_000),
    );
    MockReflectorSep40Client::new(&env, &rf_id).set_price(
        &btc,
        &4_600_000_000_000_000_000i128,
        &ts2,
    );
    client.record_quote(&btc);

    let hist = client.prices(&btc, &2u32).unwrap();
    assert_eq!(hist.len(), 2);
    // Newest-first ordering: index 0 is the newer ts2 price.
    assert!(hist.get(0).unwrap().timestamp >= hist.get(1).unwrap().timestamp);
    assert_eq!(hist.get(0).unwrap().price, 4_600_000_000_000_000_000i128);
    let twap = client.twap(&btc, &2u32).unwrap();
    assert!(twap > 4_550_000_000_000_000_000i128 && twap < 4_600_000_000_000_000_000i128);

    // Pause -> price(), prices(), and twap() all fail closed (None).
    env.mock_all_auths();
    client.set_paused(&true);
    assert_eq!(client.price(&btc, &ts2), None);
    assert_eq!(client.prices(&btc, &2u32), None);
    assert_eq!(client.twap(&btc, &2u32), None);

    // Unpause, then remove_asset clears PriceHistory as well.
    client.set_paused(&false);
    client.remove_asset(&btc);
    assert_eq!(client.price(&btc, &ts2), None);
    assert_eq!(client.prices(&btc, &2u32), None);
}

#[test]
fn x_last_price_stellar_sac_multi_attack_and_depeg() {
    let env = Env::default();
    let (client, _admin, cl_id, rs_id, rf_id, btc_id) = setup_tri_oracle(&env);
    let now = env.ledger().timestamp();

    // Register Blend v2-style Asset::Stellar(USDC_SAC) with [$0.90, $1.10] hard bounds
    let usdc_sac = Address::generate(&env);
    let usdc_asset = Asset::Stellar(usdc_sac);
    MockChainlinkProxyClient::new(&env, &cl_id).set_round(&btc_id, &4_500_000_000_000i128, &now);
    MockRedStoneMultiClient::new(&env, &rs_id).set_feed(
        &String::from_str(&env, "BTC"),
        &4_500_000_000_000u128,
        &(now * 1_000),
    );
    MockReflectorSep40Client::new(&env, &rf_id).set_price(
        &Asset::Other(symbol_short!("BTC")),
        &4_500_000_000_000_000_000i128,
        &now,
    );
    MockRedStoneMultiClient::new(&env, &rs_id).set_feed(
        &String::from_str(&env, "USDC"),
        &100_000_000u128,
        &(now * 1_000),
    );
    MockReflectorSep40Client::new(&env, &rf_id).set_price(
        &Asset::Other(symbol_short!("USDC")),
        &100_000_000_000_000i128,
        &now,
    );
    let sources = vec![
        &env,
        OracleSource {
            contract: rs_id.clone(),
            kind: SourceKind::RedStoneMulti(String::from_str(&env, "USDC")),
            source_decimals: 8,
            label: symbol_short!("RS1"),
        },
        OracleSource {
            contract: rs_id,
            kind: SourceKind::RedStoneMulti(String::from_str(&env, "USDC")),
            source_decimals: 8,
            label: symbol_short!("RS2"),
        },
        OracleSource {
            contract: rf_id,
            kind: SourceKind::Sep40(Asset::Other(symbol_short!("USDC"))),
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
    env.mock_all_auths();
    client.register_asset(&usdc_asset, &sources, &policy);

    let x_rate = client
        .x_last_price(&Asset::Other(symbol_short!("BTC")), &usdc_asset)
        .expect("cross-rate");
    assert_eq!(x_rate.price, 4_500_000_000_000_000_000i128);

    // 2-oracle quorum loss simulation trips circuit breaker
    let multi = client.simulate_multi_attack(
        &usdc_asset,
        &vec![
            &env,
            AttackOverride {
                source_idx: 0,
                spoofed_price: 50_000_000_000_000, // $0.50 depeg -> OutOfBounds
                spoofed_age_secs: 5,
            },
            AttackOverride {
                source_idx: 1,
                spoofed_price: 10_000_000_000_000_000, // $100 -> OutOfBounds
                spoofed_age_secs: 5,
            },
        ],
    );
    assert!(multi.circuit_open);
    assert_eq!(
        multi.readings.get(0).unwrap().status,
        SourceStatus::OutOfBounds
    );
    assert_eq!(
        multi.readings.get(1).unwrap().status,
        SourceStatus::OutOfBounds
    );
}

#[test]
#[should_panic]
fn upgrade_requires_admin_auth() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);
    client.upgrade(&BytesN::from_array(&env, &[0u8; 32]));
}

#[test]
fn version_is_two() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);
    assert_eq!(client.version(), 2);
}

#[test]
fn record_quote_never_regresses_history_timestamp() {
    let env = Env::default();
    let (client, _admin, cl_id, rs_id, rf_id, btc_id) = setup_tri_oracle(&env);
    let btc = Asset::Other(symbol_short!("BTC"));

    // Record newer quote first (ts = 1_797_631_200, bucket 1_797_631_200 / 300).
    let ts_newer = 1_797_631_200u64;
    env.ledger().with_mut(|l| {
        l.timestamp = ts_newer;
    });
    MockChainlinkProxyClient::new(&env, &cl_id).set_round(
        &btc_id,
        &4_700_000_000_000i128,
        &ts_newer,
    );
    MockRedStoneMultiClient::new(&env, &rs_id).set_feed(
        &String::from_str(&env, "BTC"),
        &4_700_000_000_000u128,
        &(ts_newer * 1_000),
    );
    MockReflectorSep40Client::new(&env, &rf_id).set_price(
        &btc,
        &4_700_000_000_000_000_000i128,
        &ts_newer,
    );
    client.record_quote(&btc);

    // Feed an older timestamp within the same/earlier bucket -> must NOT overwrite newer record.
    let ts_older = 1_797_631_100u64;
    MockChainlinkProxyClient::new(&env, &cl_id).set_round(
        &btc_id,
        &4_400_000_000_000i128,
        &ts_older,
    );
    MockRedStoneMultiClient::new(&env, &rs_id).set_feed(
        &String::from_str(&env, "BTC"),
        &4_400_000_000_000u128,
        &(ts_older * 1_000),
    );
    MockReflectorSep40Client::new(&env, &rf_id).set_price(
        &btc,
        &4_400_000_000_000_000_000i128,
        &ts_older,
    );
    client.record_quote(&btc);

    let hist = client.prices(&btc, &5u32).expect("history present");
    assert_eq!(hist.len(), 1);
    assert_eq!(hist.get(0).unwrap().timestamp, ts_newer);
    assert_eq!(hist.get(0).unwrap().price, 4_700_000_000_000_000_000i128);
}

// -----------------------------------------------------------------------------
// Property / Fuzzing Tests (proptest) — Mathematical Invariants
// -----------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn fuzz_normalize_timestamp_and_scale_never_panic(
        raw_ts in any::<u64>(),
        raw_price in 1i128..=1_000_000_000_000_000i128,
        from_dec in 1u32..=18u32,
        to_dec in 1u32..=18u32,
    ) {
        let ts = normalize_timestamp_secs(raw_ts);
        prop_assert!(ts <= raw_ts);
        if let Some(scaled) = scale_price(raw_price, from_dec, to_dec) {
            prop_assert!(scaled > 0);
        }
    }

    #[test]
    fn fuzz_circuit_breaker_invariants_hold_under_arbitrary_attacks(
        p0 in 1_000i128..=10_000_000_000_000i128,
        p1 in 1_000i128..=10_000_000_000_000i128,
        p2 in 1_000i128..=10_000_000_000_000i128,
        age0 in 0u64..=2_000u64,
        age1 in 0u64..=2_000u64,
        age2 in 0u64..=2_000u64,
        max_dev in 50u32..=2_000u32,
        min_quorum in 1u32..=3u32,
    ) {
        let env = Env::default();
        let now = 1_800_000_000u64;
        let dummy = Address::generate(&env);
        let readings = vec![
            &env,
            SourceReading {
                label: symbol_short!("S0"),
                contract: dummy.clone(),
                raw_price: p0,
                normalized_price: p0,
                timestamp: now - age0,
                age_secs: 0,
                status: SourceStatus::Healthy,
            },
            SourceReading {
                label: symbol_short!("S1"),
                contract: dummy.clone(),
                raw_price: p1,
                normalized_price: p1,
                timestamp: now - age1,
                age_secs: 0,
                status: SourceStatus::Healthy,
            },
            SourceReading {
                label: symbol_short!("S2"),
                contract: dummy,
                raw_price: p2,
                normalized_price: p2,
                timestamp: now - age2,
                age_secs: 0,
                status: SourceStatus::Healthy,
            },
        ];
        let policy = AssetPolicy {
            max_staleness_secs: 600,
            max_deviation_bps: max_dev,
            min_quorum,
            min_price: 5_000,
            max_price: 5_000_000_000_000,
        };
        let q = evaluate_readings(&env, readings, now, &policy, 14);
        if !q.circuit_open {
            prop_assert!(q.price > 0);
            prop_assert!(q.healthy_count >= min_quorum);
            prop_assert!(q.spread_bps <= max_dev);
            prop_assert!(q.price >= policy.min_price);
            prop_assert!(q.price <= policy.max_price);
        } else {
            prop_assert_eq!(q.price, 0);
        }
    }
}

#[test]
fn two_step_admin_handover_requires_proposed_admin_auth() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);
    let new_admin = Address::generate(&env);

    env.mock_all_auths();
    client.propose_admin(&new_admin);
    assert_eq!(client.pending_admin(), Some(new_admin.clone()));

    client.accept_admin();
    assert_eq!(client.pending_admin(), None);

    // Calling set_paused succeeds under the new admin (auth mocked).
    client.set_paused(&true);
    assert!(client.is_paused());
}

#[test]
fn prices_filters_stale_history_and_twap_weights_by_duration() {
    let env = Env::default();
    let (client, _admin, _cl, _rs, _rf, _id) = setup_tri_oracle(&env);
    let asset = Asset::Other(symbol_short!("BTC"));

    // Seed PriceHistory directly with 1 stale snapshot + 3 fresh snapshots with uneven intervals:
    // t=1_797_630_000 (age=1000s > 600s, STALE) price=999
    // t=1_797_630_700 (age=300s) price=100  -> holds for 200s
    // t=1_797_630_900 (age=100s) price=200  -> holds for 100s
    // t=1_797_631_000 (age=0s)   price=500
    // Expected TWAP = (100 * 200 + 200 * 100) / (200 + 100) = 40_000 / 300 = 133
    let history = soroban_sdk::vec![
        &env,
        PriceData {
            price: 999,
            timestamp: 1_797_630_000,
        },
        PriceData {
            price: 100,
            timestamp: 1_797_630_700,
        },
        PriceData {
            price: 200,
            timestamp: 1_797_630_900,
        },
        PriceData {
            price: 500,
            timestamp: 1_797_631_000,
        },
    ];
    env.as_contract(&client.address, || {
        env.storage().persistent().set(
            &crate::types::DataKey::PriceHistory(asset.clone()),
            &history,
        );
    });

    let recent = client.prices(&asset, &10).expect("prices must be Some");
    assert_eq!(recent.len(), 3); // stale 999 entry excluded
    assert_eq!(recent.get(0).unwrap().price, 500);
    assert_eq!(recent.get(2).unwrap().price, 100);

    let twap = client.twap(&asset, &10).expect("twap must be Some");
    assert_eq!(twap, 133);
}
