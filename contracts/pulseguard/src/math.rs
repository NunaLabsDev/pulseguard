use soroban_sdk::{symbol_short, Env, Vec};

use crate::types::{AssetPolicy, GuardedQuote, SourceReading, SourceStatus};

// Re-export formally verified pure `#![no_std]` arithmetic core (`crates/pulseguard-math`).
pub use pulseguard_math::{
    deviation_bps, median_of_sorted, normalize_timestamp_secs, scale_price, sort_i128_in_place,
    BPS_DENOM, MAX_FUTURE_SKEW_SECS, MILLISECOND_TS_THRESHOLD,
};

/// Evaluates raw upstream readings against freshness, hard price bounds, median outlier rejection,
/// cross-source spread, and minimum quorum to produce a deterministic `GuardedQuote`.
pub fn evaluate_readings(
    env: &Env,
    raw_readings: Vec<SourceReading>,
    now_secs: u64,
    policy: &AssetPolicy,
    out_decimals: u32,
) -> GuardedQuote {
    const MAX_SOURCES: usize = 8;
    let configured_count = raw_readings.len();

    // Pass 1: Validate positivity, timestamp freshness, and hard RWA/stablecoin price bounds.
    let mut validated: Vec<SourceReading> = Vec::new(env);
    let mut candidate_prices = [0i128; MAX_SOURCES];
    let mut candidate_len: usize = 0;

    for mut r in raw_readings.iter() {
        if r.status != SourceStatus::Healthy {
            validated.push_back(r);
            continue;
        }
        if r.normalized_price <= 0 {
            r.status = SourceStatus::NonPositive;
            validated.push_back(r);
            continue;
        }
        let norm_ts = normalize_timestamp_secs(r.timestamp);
        r.timestamp = norm_ts;

        // Reject excessively future timestamps or stale timestamps.
        if norm_ts > now_secs.saturating_add(MAX_FUTURE_SKEW_SECS) {
            r.status = SourceStatus::Stale;
            r.age_secs = 0;
            validated.push_back(r);
            continue;
        }
        let age = now_secs.saturating_sub(norm_ts);
        r.age_secs = age;
        if norm_ts == 0 || age > policy.max_staleness_secs {
            r.status = SourceStatus::Stale;
            validated.push_back(r);
            continue;
        }

        // Hard price-band guard (kills single/all-feed 100x spikes like YieldBlox USTRY exploit).
        if (policy.min_price > 0 && r.normalized_price < policy.min_price)
            || (policy.max_price > 0 && r.normalized_price > policy.max_price)
        {
            r.status = SourceStatus::OutOfBounds;
            validated.push_back(r);
            continue;
        }

        if candidate_len < MAX_SOURCES {
            candidate_prices[candidate_len] = r.normalized_price;
            candidate_len += 1;
        }
        validated.push_back(r);
    }

    if candidate_len == 0 {
        return GuardedQuote {
            price: 0,
            timestamp: now_secs,
            decimals: out_decimals,
            spread_bps: 0,
            healthy_count: 0,
            configured_count,
            circuit_open: true,
            trip_reason: symbol_short!("NO_FEEDS"),
            readings: validated,
        };
    }

    // Pass 2: Compute initial median across all valid candidates.
    sort_i128_in_place(&mut candidate_prices[..candidate_len]);
    let initial_median = median_of_sorted(&candidate_prices[..candidate_len]).unwrap_or(0);

    // Pass 3: Reject outliers deviating more than `max_deviation_bps` from the initial median.
    let mut final_readings: Vec<SourceReading> = Vec::new(env);
    let mut healthy_prices = [0i128; MAX_SOURCES];
    let mut healthy_len: usize = 0;
    let mut latest_healthy_ts: u64 = 0;
    let mut outlier_count: u32 = 0;

    for mut r in validated.iter() {
        if r.status == SourceStatus::Healthy {
            let dev = deviation_bps(r.normalized_price, initial_median).unwrap_or(u32::MAX);
            if dev > policy.max_deviation_bps {
                r.status = SourceStatus::Outlier;
                outlier_count += 1;
            } else {
                if healthy_len < MAX_SOURCES {
                    healthy_prices[healthy_len] = r.normalized_price;
                    healthy_len += 1;
                }
                if r.timestamp > latest_healthy_ts {
                    latest_healthy_ts = r.timestamp;
                }
            }
        }
        final_readings.push_back(r);
    }

    let healthy_count = healthy_len as u32;
    if healthy_count < policy.min_quorum || healthy_len == 0 {
        let reason = if outlier_count > 0 {
            symbol_short!("OUTLIER")
        } else {
            symbol_short!("QUORUM")
        };
        return GuardedQuote {
            price: 0,
            timestamp: if latest_healthy_ts > 0 {
                latest_healthy_ts
            } else {
                now_secs
            },
            decimals: out_decimals,
            spread_bps: 0,
            healthy_count,
            configured_count,
            circuit_open: true,
            trip_reason: reason,
            readings: final_readings,
        };
    }

    // Pass 4: Compute final median and cross-oracle spread among surviving healthy sources.
    sort_i128_in_place(&mut healthy_prices[..healthy_len]);
    let final_median = median_of_sorted(&healthy_prices[..healthy_len]).unwrap_or(0);
    let min_p = healthy_prices[0];
    let max_p = healthy_prices[healthy_len - 1];
    let spread_bps = max_p
        .checked_sub(min_p)
        .and_then(|d| d.checked_mul(BPS_DENOM))
        .and_then(|n| n.checked_div(final_median))
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(u32::MAX);

    if spread_bps > policy.max_deviation_bps {
        return GuardedQuote {
            price: 0,
            timestamp: latest_healthy_ts,
            decimals: out_decimals,
            spread_bps,
            healthy_count,
            configured_count,
            circuit_open: true,
            trip_reason: symbol_short!("SPREAD"),
            readings: final_readings,
        };
    }

    GuardedQuote {
        price: final_median,
        timestamp: latest_healthy_ts,
        decimals: out_decimals,
        spread_bps,
        healthy_count,
        configured_count,
        circuit_open: false,
        trip_reason: symbol_short!("OK"),
        readings: final_readings,
    }
}
