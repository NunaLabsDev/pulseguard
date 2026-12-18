use soroban_sdk::{contracttype, vec, Env, IntoVal, Symbol, Val, I256, U256};

use crate::math::{normalize_timestamp_secs, scale_price};
use crate::types::{OracleSource, PriceData, SourceKind, SourceReading, SourceStatus};

/// Exact Chainlink Stellar Data Feeds Proxy return type (`CBUF6IAD...` on Testnet).
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChainlinkRound {
    pub answer: I256,
    pub round_id: u64,
    pub timestamp: u64,
}

/// Exact RedStone Multi-Feed return type (`CBIHT4HV...` on Testnet).
/// Note: `package_timestamp` and `write_timestamp` are Unix milliseconds.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RedStonePriceData {
    pub package_timestamp: u64,
    pub price: U256,
    pub write_timestamp: u64,
}

fn unavailable_reading(source: &OracleSource) -> SourceReading {
    SourceReading {
        label: source.label.clone(),
        contract: source.contract.clone(),
        raw_price: 0,
        normalized_price: 0,
        timestamp: 0,
        age_secs: 0,
        status: SourceStatus::Unavailable,
    }
}

/// Safely queries a single upstream oracle using `env.try_invoke_contract`.
///
/// Fault-isolated by design: if an upstream oracle reverts, is paused, or returns a
/// contract error, `read_source` returns `SourceStatus::Unavailable` instead of
/// reverting the caller's transaction, allowing remaining healthy feeds to maintain quorum.
pub fn read_source(env: &Env, source: &OracleSource, out_decimals: u32) -> SourceReading {
    match &source.kind {
        SourceKind::ChainlinkProxy(data_id) => {
            let args: soroban_sdk::Vec<Val> = vec![
                env,
                data_id.clone().into_val(env),
                source.source_decimals.into_val(env),
            ];
            let call = env.try_invoke_contract::<ChainlinkRound, soroban_sdk::InvokeError>(
                &source.contract,
                &Symbol::new(env, "latest_round"),
                args,
            );
            match call {
                Ok(Ok(round)) => {
                    let raw_price = match round.answer.to_i128() {
                        Some(v) => v,
                        None => {
                            return SourceReading {
                                status: SourceStatus::NonPositive,
                                ..unavailable_reading(source)
                            };
                        }
                    };
                    let norm_ts = normalize_timestamp_secs(round.timestamp);
                    match scale_price(raw_price, source.source_decimals, out_decimals) {
                        Some(normalized_price) => SourceReading {
                            label: source.label.clone(),
                            contract: source.contract.clone(),
                            raw_price,
                            normalized_price,
                            timestamp: norm_ts,
                            age_secs: 0,
                            status: SourceStatus::Healthy,
                        },
                        None => SourceReading {
                            label: source.label.clone(),
                            contract: source.contract.clone(),
                            raw_price,
                            normalized_price: 0,
                            timestamp: norm_ts,
                            age_secs: 0,
                            status: SourceStatus::NonPositive,
                        },
                    }
                }
                _ => unavailable_reading(source),
            }
        }
        SourceKind::RedStoneMulti(feed_id) => {
            let args: soroban_sdk::Vec<Val> = vec![env, feed_id.clone().into_val(env)];
            let call = env.try_invoke_contract::<RedStonePriceData, soroban_sdk::InvokeError>(
                &source.contract,
                &Symbol::new(env, "read_price_data_for_feed"),
                args,
            );
            match call {
                Ok(Ok(data)) => {
                    let raw_u128 = match data.price.to_u128() {
                        Some(v) if v <= i128::MAX as u128 => v as i128,
                        _ => {
                            return SourceReading {
                                status: SourceStatus::NonPositive,
                                ..unavailable_reading(source)
                            };
                        }
                    };
                    // Prefer package_timestamp (signed source time); fallback to write_timestamp.
                    let raw_ts = if data.package_timestamp > 0 {
                        data.package_timestamp
                    } else {
                        data.write_timestamp
                    };
                    let norm_ts = normalize_timestamp_secs(raw_ts);
                    match scale_price(raw_u128, source.source_decimals, out_decimals) {
                        Some(normalized_price) => SourceReading {
                            label: source.label.clone(),
                            contract: source.contract.clone(),
                            raw_price: raw_u128,
                            normalized_price,
                            timestamp: norm_ts,
                            age_secs: 0,
                            status: SourceStatus::Healthy,
                        },
                        None => SourceReading {
                            label: source.label.clone(),
                            contract: source.contract.clone(),
                            raw_price: raw_u128,
                            normalized_price: 0,
                            timestamp: norm_ts,
                            age_secs: 0,
                            status: SourceStatus::NonPositive,
                        },
                    }
                }
                _ => unavailable_reading(source),
            }
        }
        SourceKind::Sep40(upstream_asset) => {
            let args: soroban_sdk::Vec<Val> = vec![env, upstream_asset.clone().into_val(env)];
            let call = env.try_invoke_contract::<Option<PriceData>, soroban_sdk::InvokeError>(
                &source.contract,
                &Symbol::new(env, "lastprice"),
                args,
            );
            match call {
                Ok(Ok(Some(pd))) => {
                    let norm_ts = normalize_timestamp_secs(pd.timestamp);
                    match scale_price(pd.price, source.source_decimals, out_decimals) {
                        Some(normalized_price) => SourceReading {
                            label: source.label.clone(),
                            contract: source.contract.clone(),
                            raw_price: pd.price,
                            normalized_price,
                            timestamp: norm_ts,
                            age_secs: 0,
                            status: SourceStatus::Healthy,
                        },
                        None => SourceReading {
                            label: source.label.clone(),
                            contract: source.contract.clone(),
                            raw_price: pd.price,
                            normalized_price: 0,
                            timestamp: norm_ts,
                            age_secs: 0,
                            status: SourceStatus::NonPositive,
                        },
                    }
                }
                _ => unavailable_reading(source),
            }
        }
    }
}
