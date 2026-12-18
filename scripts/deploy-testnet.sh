#!/usr/bin/env bash
set -euo pipefail

# Deploys PulseGuard to Stellar Testnet, registers BTC/ETH/XLM/USDC tri-oracle feeds
# (Chainlink Proxy + RedStone Multi-Feed + Reflector External), records live guarded quotes,
# and writes public contract metadata + transaction hashes to deployments/testnet.json.

export PATH="$HOME/.cargo/bin:$PATH"

KEY_NAME="${STELLAR_DEPLOY_KEY:-pulseguard-testnet-deployer}"
WASM_PATH="target/wasm32v1-none/release/pulseguard.wasm"

if [[ ! -f "$WASM_PATH" ]]; then
  echo "Building optimized WASM..."
  stellar contract build --optimize
fi

if ! stellar keys address "$KEY_NAME" >/dev/null 2>&1; then
  echo "Generating and funding Testnet deployer key ($KEY_NAME)..."
  stellar keys generate "$KEY_NAME" --network testnet --fund
fi

ADMIN_ADDR="$(stellar keys address "$KEY_NAME")"
echo "Deployer/Admin Testnet Address: $ADMIN_ADDR"

# Verified Stellar Testnet Upstream Oracle Contracts
CHAINLINK_PROXY="CBUF6IADAWPWIDWRTHJNINKXHG2UTIQ6TU2F2HRAXWAI7OT3KJPKK6O4"
REDSTONE_MULTI="CBIHT4HVRIT5OMVLSXZ44J2ZAXYBDDGOSCN3LTN2DOC6SWHDS5IP6BK3"
REFLECTOR_EXT="CCYOZJCOPG34LLQQ7N24YXBM7LL62R7ONMZ3G6WZAAYPB5OYKOMJRN63"

# Verified Chainlink Testnet 32-byte data_ids (without 0x prefix)
CL_BTC="01a0b4d920000332000000000000000000000000000000000000000000000000"
CL_ETH="01d585327c000332000000000000000000000000000000000000000000000000"
CL_XLM="017be2f55a000332000000000000000000000000000000000000000000000000"
CL_USDC="01a80ff216000332000000000000000000000000000000000000000000000000"

if [[ -n "${PULSEGUARD_CONTRACT_ID:-}" ]]; then
  CONTRACT_ID="$PULSEGUARD_CONTRACT_ID"
  echo "Using existing Contract ID: $CONTRACT_ID"
else
  echo "Deploying PulseGuard contract to Stellar Testnet..."
  CONTRACT_ID="$(stellar contract deploy \
    --wasm "$WASM_PATH" \
    --source-account "$KEY_NAME" \
    --network testnet \
    -- \
    --admin "$ADMIN_ADDR" \
    --base '{"Other":"USD"}' \
    --decimals 14 \
    --resolution 300 2>/dev/null | tail -n 1 | tr -d '[:space:]')"
  echo "Deployed Contract ID: $CONTRACT_ID"
fi

register_tri_asset() {
  local sym="$1"
  local cl_id="$2"
  local max_stale="$3"
  local max_dev="$4"
  local min_p="$5"
  local max_p="$6"

  echo "Registering $sym (Chainlink + RedStone + Reflector)..."
  stellar contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$KEY_NAME" \
    --network testnet \
    -- register_asset \
    --asset "{\"Other\":\"$sym\"}" \
    --sources "[
      {\"contract\":\"$CHAINLINK_PROXY\",\"kind\":{\"ChainlinkProxy\":\"$cl_id\"},\"source_decimals\":8,\"label\":\"CLINK\"},
      {\"contract\":\"$REDSTONE_MULTI\",\"kind\":{\"RedStoneMulti\":\"$sym\"},\"source_decimals\":8,\"label\":\"RSTONE\"},
      {\"contract\":\"$REFLECTOR_EXT\",\"kind\":{\"Sep40\":{\"Other\":\"$sym\"}},\"source_decimals\":14,\"label\":\"REFL\"}
    ]" \
    --policy "{\"max_staleness_secs\":$max_stale,\"max_deviation_bps\":$max_dev,\"min_quorum\":2,\"min_price\":\"$min_p\",\"max_price\":\"$max_p\"}"
}

# Register 4 live tri-oracle feeds (Testnet staleness window accommodates testnet updater cadences;
# USDC includes strict hard price bounds [$0.90, $1.10] in 14 decimals to block 100x spikes).
register_tri_asset "BTC"  "$CL_BTC"  86400 300 0 0
register_tri_asset "ETH"  "$CL_ETH"  86400 300 0 0
register_tri_asset "XLM"  "$CL_XLM"  86400 350 0 0
register_tri_asset "USDC" "$CL_USDC" 86400 200 90000000000000 110000000000000

echo "Recording live guarded quotes on-chain (emitting QuoteRecorded events)..."
for sym in BTC ETH XLM USDC; do
  stellar contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$KEY_NAME" \
    --network testnet \
    -- record_quote \
    --asset "{\"Other\":\"$sym\"}"
done

mkdir -p deployments
cat > deployments/testnet.json <<EOF
{
  "network": "testnet",
  "network_passphrase": "Test SDF Network ; September 2015",
  "rpc_url": "https://soroban-testnet.stellar.org",
  "contract_id": "$CONTRACT_ID",
  "admin": "$ADMIN_ADDR",
  "decimals": 14,
  "resolution": 300,
  "upstream_oracles": {
    "chainlink_proxy": "$CHAINLINK_PROXY",
    "redstone_multi": "$REDSTONE_MULTI",
    "reflector_external": "$REFLECTOR_EXT"
  },
  "assets": ["BTC", "ETH", "XLM", "USDC"]
}
EOF

echo "Saved deployments/testnet.json"
