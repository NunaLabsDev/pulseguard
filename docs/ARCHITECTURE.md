# PulseGuard — Architecture Specification (v0.2.0)

## 1. Motivation: The $10.8M YieldBlox Blend v2 Single-Oracle Lesson

On February 22, 2026, a single thin-liquidity Stellar DEX oracle feed (`USTRY`) was manipulated ~100× (`$1.06 -> >$100`), draining ~$10.8M from a Blend v2 lending pool even though the lending contracts themselves had zero bugs.

Meanwhile, Stellar shipped major oracle diversity in 2026 (**Chainlink Data Feeds**, **RedStone**, **Reflector**), but every provider exposes a **different contract ABI, decimal precision, and timestamp unit**:

| Provider | Stellar Testnet Contract | Native Interface | Decimals | Timestamp Unit |
| :--- | :--- | :--- | :---: | :---: |
| **Chainlink Proxy** | `CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4` | `latest_round(data_id, 18)` *(NOT SEP-40)* | `18` | Seconds |
| **RedStone Multi-Feed** | `CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3` | `read_price_data_for_feed(feed_id)` *(NOT SEP-40)* | `8` | **Milliseconds** |
| **Reflector External** | `CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63` | Native **SEP-40** `lastprice(Asset)` | `14` | Seconds |

## 2. Drop-In Universal SEP-40 + Fail-Closed Circuit Breaker

**PulseGuard v0.2.0** bridges all three providers behind a single upgradeable **SEP-40** contract supporting both `Asset::Other(Symbol)` and **Blend v2 `Asset::Stellar(SAC_Address)`** keys, plus Reflector extensions `twap(asset, records)` and `x_last_price(base_asset, quote_asset)`.

```text
  DeFi Protocol (Blend v2.1 / GuardedLendingConsumer / Templar / DeFindex)
           │  standard SEP-40: lastprice(Asset::Stellar(USDC_SAC))
           ▼
  ┌────────────────────────────────────────────────────────┐
  │            PulseGuard v0.2.0 (Soroban P30)             │
  │  1. Fault-isolated try_invoke_contract() per source    │
  │     · Chainlink Proxy (I256, 18 dec -> 14 dec, sec)    │
  │     · RedStone Multi  (U256,  8 dec -> 14 dec, ms->sec)│
  │     · Reflector SEP40 (i128, 14 dec, sec)              │
  │  2. Reject NonPositive, Stale (> max_staleness),       │
  │     future skew (>120s), and OutOfBounds (min/max)     │
  │  3. Compute median + reject Outlier (> max_dev_bps)    │
  │  4. Enforce min_quorum & max total spread_bps          │
  │     · Healthy  -> Some(PriceData { price, timestamp }) │
  │     · Tripped  -> None (fail-closed across lastprice,  │
  │                   price, prices, and twap!)            │
  └────────────────────────────────────────────────────────┘
```

## 3. Companion Contract: `GuardedLendingConsumer`

Deployed at `CAKMRRH3KLGKG2BGRVJRO4YRG364ZAUJRPMVOW5PZ3CASIU47N4AYAJR` on Testnet, demonstrating real Blend v2-style `lastprice(Asset::Stellar(USDC_SAC))` integration and on-chain `simulate_yieldblox_comparison` math comparing unguarded single-oracle borrowing power vs PulseGuard-protected borrowing power.

## 4. Security, Protocol 30 & Storage Hygiene

- **Upgradeable Stable Address:** `upgrade(new_wasm_hash)` uses `env.deployer().update_current_contract(ContractExecutable::Wasm(h))` gated by `require_admin`, satisfying SEP-40's stable-address invariant for immutable Blend v2 pools.
- **TWAP Bucket Deduplication:** Permissionless `record_quote` overwrites the latest ring-buffer slot when `timestamp / resolution` matches the previous slot, preventing single-ledger griefing wipes of the 24-record TWAP buffer.
- **Fail-Closed History & Delisting:** `price()` and `prices()` check `is_paused`, `AssetConfig` existence, staleness, and live `guarded_quote().circuit_open`; `prices()` returns **newest-first**; `remove_asset` deletes `PriceHistory`.
- **SEP-46 Metadata:** `contractmeta!` embeds `version`, `source_repo`, and `standard`.
- **Math & Fuzzing:** Compiled with `overflow-checks = true`, `I256` cross-rates (`x_last_price`), and verified by unit tests + `512` `proptest` fuzzing cases.
