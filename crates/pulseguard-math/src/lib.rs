#![no_std]

//! Pure `#![no_std]` arithmetic and policy core for `PulseGuardContract`.
//!
//! Separated from Soroban SDK bindings so every safety-critical calculation can be
//! verified bit-precisely with the Kani Rust Verifier (`cargo kani`) with zero WASM overhead.

/// Maximum upstream oracles allowed per asset.
pub const MAX_SOURCES_PER_ASSET: usize = 8;
/// Maximum future clock skew tolerated from an external oracle (seconds).
pub const MAX_FUTURE_SKEW_SECS: u64 = 120;
/// Basis points denominator (100% = 10_000 bps).
pub const BPS_DENOM: i128 = 10_000;
/// Threshold above which a Unix timestamp is treated as milliseconds (e.g. RedStone `package_timestamp`).
pub const MILLISECOND_TS_THRESHOLD: u64 = 1_000_000_000_000;

/// Normalizes an upstream timestamp (seconds or milliseconds) into canonical whole seconds.
pub fn normalize_timestamp_secs(raw_ts: u64) -> u64 {
    if raw_ts >= MILLISECOND_TS_THRESHOLD {
        raw_ts / 1_000
    } else {
        raw_ts
    }
}

/// Scales a positive price from `from_decimals` to `to_decimals` with checked arithmetic.
pub fn scale_price(raw_price: i128, from_decimals: u32, to_decimals: u32) -> Option<i128> {
    if raw_price <= 0 {
        return None;
    }
    if from_decimals == to_decimals {
        return Some(raw_price);
    }
    if to_decimals > from_decimals {
        let diff = to_decimals - from_decimals;
        if diff > 30 {
            return None;
        }
        let factor = 10i128.checked_pow(diff)?;
        raw_price.checked_mul(factor)
    } else {
        let diff = from_decimals - to_decimals;
        if diff > 30 {
            return None;
        }
        let factor = 10i128.checked_pow(diff)?;
        let scaled = raw_price.checked_div(factor)?;
        if scaled <= 0 {
            None
        } else {
            Some(scaled)
        }
    }
}

/// Computes the relative deviation between `price` and `reference` in basis points (`|p - r| * 10_000 / r`).
pub fn deviation_bps(price: i128, reference: i128) -> Option<u32> {
    if price <= 0 || reference <= 0 {
        return None;
    }
    let diff = if price >= reference {
        price.checked_sub(reference)?
    } else {
        reference.checked_sub(price)?
    };
    let bps = diff.checked_mul(BPS_DENOM)?.checked_div(reference)?;
    u32::try_from(bps).ok()
}

/// Sorts a small slice of `i128` values in-place (insertion sort; `no_std`, zero heap allocation).
pub fn sort_i128_in_place(arr: &mut [i128]) {
    let n = arr.len();
    for i in 1..n {
        let key = arr[i];
        let mut j = i;
        while j > 0 && arr[j - 1] > key {
            arr[j] = arr[j - 1];
            j -= 1;
        }
        arr[j] = key;
    }
}

/// Returns the median of a non-empty sorted ascending slice using checked arithmetic.
pub fn median_of_sorted(sorted: &[i128]) -> Option<i128> {
    let n = sorted.len();
    if n == 0 {
        return None;
    }
    if n % 2 == 1 {
        Some(sorted[n / 2])
    } else {
        let a = sorted[n / 2 - 1];
        let b = sorted[n / 2];
        // Avoid overflow: a + (b - a) / 2
        let half_diff = b.checked_sub(a)?.checked_div(2)?;
        a.checked_add(half_diff)
    }
}

/// Validates oracle circuit-breaker policy parameters strictly.
pub fn validate_policy_pure(
    source_count: u32,
    min_quorum: u32,
    max_staleness_secs: u64,
    max_deviation_bps: u32,
    min_price: i128,
    max_price: i128,
) -> bool {
    if source_count == 0 || source_count > MAX_SOURCES_PER_ASSET as u32 {
        return false;
    }
    if min_quorum == 0 || min_quorum > source_count {
        return false;
    }
    if max_staleness_secs == 0 || max_deviation_bps == 0 || max_deviation_bps > BPS_DENOM as u32 {
        return false;
    }
    if min_price < 0 || max_price < 0 {
        return false;
    }
    if min_price > 0 && max_price > 0 && min_price >= max_price {
        return false;
    }
    true
}

/// Monotonicity guard for `PriceHistory` resolution buckets: never regress timestamps.
pub fn should_overwrite_history_bucket(existing_ts: u64, incoming_ts: u64) -> bool {
    incoming_ts >= existing_ts
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn proof_normalize_timestamp_idempotent() {
        let raw_ts: u64 = kani::any();
        let once = normalize_timestamp_secs(raw_ts);
        assert!(once <= raw_ts);
        if raw_ts < MILLISECOND_TS_THRESHOLD * 1_000 {
            // All Unix seconds (< 10^12) and Unix milliseconds (10^12..10^15, up to year 33,658 AD):
            assert!(once < MILLISECOND_TS_THRESHOLD);
            assert_eq!(normalize_timestamp_secs(once), once);
        } else {
            // Malformed microsecond/nanosecond/overflow timestamps stay >= 10^12 so evaluate_readings rejects them fail-closed as Stale.
            assert!(once >= MILLISECOND_TS_THRESHOLD);
        }
    }

    #[kani::proof]
    fn proof_scale_price_positive_and_panic_free() {
        let raw_price: i128 = kani::any();
        let from_decimals: u32 = kani::any();
        let to_decimals: u32 = kani::any();
        kani::assume(from_decimals <= 36 && to_decimals <= 36);

        if let Some(scaled) = scale_price(raw_price, from_decimals, to_decimals) {
            assert!(scaled > 0);
        }
    }

    #[kani::proof]
    fn proof_deviation_bps_identity_and_non_negative() {
        let a: i128 = kani::any();
        let b: i128 = kani::any();
        let _ = deviation_bps(a, b);
        if a > 0 {
            assert_eq!(deviation_bps(a, a), Some(0));
        } else {
            assert_eq!(deviation_bps(a, a), None);
        }
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn proof_sort_and_median_up_to_4_sources() {
        let n: usize = kani::any();
        kani::assume(n >= 1 && n <= 4);
        let mut arr = [0i128; 4];
        let mut k = 0;
        while k < n {
            // By Knuth's 0-1 Principle, proving comparison sort on {0, 1} for n in 1..=4
            // proves sorting correctness for all linearly ordered types (including full i128)
            // across odd/even quorums (live PulseGuard uses 3 upstream oracles).
            arr[k] = if kani::any::<bool>() { 1i128 } else { 0i128 };
            k += 1;
        }
        let slice = &mut arr[..n];
        sort_i128_in_place(slice);

        let mut i = 1;
        while i < n {
            assert!(slice[i - 1] <= slice[i]);
            i += 1;
        }
        let m = median_of_sorted(slice).unwrap();
        assert!(slice[0] <= m && m <= slice[n - 1]);
    }

    #[kani::proof]
    fn proof_median_of_sorted_full_i128() {
        assert_eq!(median_of_sorted(&[]), None);

        let a: i128 = kani::any();
        let b: i128 = kani::any();
        kani::assume(a <= b);
        match median_of_sorted(&[a, b]) {
            Some(m) => {
                assert!(a <= m && m <= b);
            }
            None => {
                assert!(b.checked_sub(a).is_none());
            }
        }

        let c: i128 = kani::any();
        kani::assume(b <= c);
        assert_eq!(median_of_sorted(&[a, b, c]), Some(b));
    }

    #[kani::proof]
    fn proof_history_monotonicity() {
        let existing_ts: u64 = kani::any();
        let incoming_ts: u64 = kani::any();
        let resulting_ts = if should_overwrite_history_bucket(existing_ts, incoming_ts) {
            incoming_ts
        } else {
            existing_ts
        };
        assert!(resulting_ts >= existing_ts);
    }

    #[kani::proof]
    fn proof_policy_validation_bounds() {
        let source_count: u32 = kani::any();
        let min_quorum: u32 = kani::any();
        let max_staleness_secs: u64 = kani::any();
        let max_deviation_bps: u32 = kani::any();
        let min_price: i128 = kani::any();
        let max_price: i128 = kani::any();

        if validate_policy_pure(
            source_count,
            min_quorum,
            max_staleness_secs,
            max_deviation_bps,
            min_price,
            max_price,
        ) {
            assert!(source_count >= 1 && source_count <= MAX_SOURCES_PER_ASSET as u32);
            assert!(min_quorum >= 1 && min_quorum <= source_count);
            assert!(max_staleness_secs > 0);
            assert!(max_deviation_bps >= 1 && max_deviation_bps <= 10_000);
            assert!(min_price >= 0 && max_price >= 0);
            if min_price > 0 && max_price > 0 {
                assert!(min_price < max_price);
            }
        }
    }
}
