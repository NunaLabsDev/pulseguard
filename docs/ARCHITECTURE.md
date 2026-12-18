# PulseGuard — Architecture Specification

## 1. Motivation: The $10.8M YieldBlox Blend v2 Single-Oracle Lesson

On February 22, 2026, a single thin-liquidity Stellar DEX oracle feed (`USTRY`) was manipulated ~100× (`$1.06 -> >$100`), draining ~$10.8M from a Blend v2 lending pool even though the lending contracts themselves had zero bugs.

Meanwhile, Stellar shipped major oracle diversity in 2026 (**Chainlink Data Feeds**, **RedStone**, **Reflector**), but every provider exposes a **different contract ABI, decimal precision, and timestamp unit**:

| Provider | Stellar Testnet Contract | Native Interface | Decimals | Timestamp Unit |
| :--- | :--- | :--- | :---: | :---: |
| **Chainlink Proxy** | `CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4` | `latest_round(data_id, decimals)` *(NOT SEP-40)* | `8` / `18` | Seconds |
| **RedStone Multi-Feed** | `CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3` | `read_price_data_for_feed(feed_id)` *(NOT SEP-40)* | `8` | **Milliseconds** |
| **Reflector External** | `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` | Native **SEP-40** `lastprice(Asset)` | `14` | Seconds |

## 2. Solution: Drop-In Universal SEP-40 + Fail-Closed Circuit Breaker

**PulseGuard** bridges all three providers behind a single **SEP-40 (`lastprice`, `price`, `prices`, `decimals`, `resolution`, `base`, `assets`)** Soroban Protocol 30 contract so any **Blend v2.1**, **Templar**, **DeFindex**, or DEX/RWA contract can upgrade from single-oracle risk to tri-oracle protection with **zero contract code changes**.

```text
  DeFi Protocol (Blend v2.1 / Templar / DeFindex / DEX)
           │  standard SEP-40: lastprice(Asset::Other("BTC"))
           ▼
  ┌────────────────────────────────────────────────────────┐
  │                 PulseGuard (Soroban P30)               │
  │  1. Fault-isolated try_invoke_contract() per source    │
  │     · Chainlink Proxy (I256, 8 dec, sec)               │
  │     · RedStone Multi  (U256, 8 dec, ms -> sec)         │
  │     · Reflector SEP40 (i128, 14 dec, sec)              │
  │  2. Normalize decimals -> 14 dec & timestamps -> sec   │
  │  3. Reject NonPositive, Stale (> max_staleness),       │
  │     future skew (>120s), and OutOfBounds (min/max)     │
  │  4. Compute median + reject Outlier (> max_dev_bps)    │
  │  5. Enforce min_quorum & max cross-source spread_bps   │
  │     · Healthy  -> Some(PriceData { price, timestamp }) │
  │     · Tripped  -> None (fail-closed circuit breaker)   │
  └────────────────────────────────────────────────────────┘
```

## 3. Protocol 30 ("Bell") & Storage Hygiene

- **Timestamp Normalization (`CAP-88` awareness):** CAP-88 introduces millisecond close times in ledger headers while Soroban's `env.ledger().timestamp()` returns whole seconds; RedStone payloads carry millisecond `package_timestamp` values while Chainlink and Reflector carry seconds. PulseGuard deterministically normalizes both into whole seconds before freshness checks.
- **Fault Isolation:** Every upstream cross-contract invocation uses `env.try_invoke_contract`. An upstream pause, panic, or error yields `SourceStatus::Unavailable` rather than reverting the entire transaction.
- **Storage & TTL:** Singleton metadata (`Admin`, `Paused`, `Decimals`, `Resolution`, `BaseAsset`) lives in `Instance` storage; per-asset configs (`AssetConfig`) and bounded history (`PriceHistory`, capped at 24 entries) live in `Persistent` storage with proactive `extend_ttl` on reads and writes.
- **Checked Arithmetic:** Compiled with `overflow-checks = true` and `checked_mul` / `checked_div` / `checked_sub` throughout; verified via `proptest` fuzzing.
