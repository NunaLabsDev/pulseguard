#!/usr/bin/env bash
set -euo pipefail

# Deploys PulseGuard v0.2.0 + GuardedLendingConsumer demo to Stellar Testnet,
# registers BTC/ETH/XLM/USDC tri-oracle feeds (Chainlink 18-dec + RedStone + Reflector)
# plus Blend v2-compatible Asset::Stellar(SAC) feeds for XLM_SAC and USDC_SAC,
# records live guarded quotes, and writes deployments/testnet.json.

export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
export STELLAR_NO_UPDATE_CHECK=1

KEY_NAME="${STELLAR_DEPLOY_KEY:-pulseguard-testnet-deployer}"
WASM_PATH="target/wasm32v1-none/release/pulseguard.wasm"
DEMO_WASM_PATH="target/wasm32v1-none/release/pulseguard_lending_demo.wasm"

echo "Building optimized Protocol 30 WASMs..."
stellar contract build --optimize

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
REFLECTOR_FX="CCSSOHTBL3LEWUCBBEB5NJFC2OKFRC74OWEIJIZLRJBGAAU4VMU5NV4W"

# Verified Stellar Testnet SAC Contracts (Blend v2 PoolOracle keys)
XLM_SAC="CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC"
USDC_SAC="CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA"

# Verified Chainlink Testnet 32-byte data_ids (without 0x prefix; queried at 18 decimals)
CL_BTC="01a0b4d920000332000000000000000000000000000000000000000000000000"
CL_ETH="01d585327c000332000000000000000000000000000000000000000000000000"
CL_XLM="017be2f55a000332000000000000000000000000000000000000000000000000"
CL_USDC="01a80ff216000332000000000000000000000000000000000000000000000000"

if [[ -n "${PULSEGUARD_CONTRACT_ID:-}" ]]; then
  CONTRACT_ID="$PULSEGUARD_CONTRACT_ID"
  echo "Using existing PulseGuard Contract ID: $CONTRACT_ID"
else
  echo "Deploying PulseGuard v0.2.0 to Stellar Testnet..."
  DEPLOY_OUT="$(stellar contract deploy \
    --wasm "$WASM_PATH" \
    --source-account "$KEY_NAME" \
    --network testnet \
    -- \
    --admin "$ADMIN_ADDR" \
    --base '{"Other":"USD"}' \
    --decimals 14 \
    --resolution 300 2>&1)"
  echo "$DEPLOY_OUT"
  CONTRACT_ID="$(printf '%s\n' "$DEPLOY_OUT" | tail -n 1 | tr -d '[:space:]')"
  if [[ ! "$CONTRACT_ID" =~ ^C[A-Z2-7]{55}$ ]]; then
    echo "ERROR: Invalid deployed Contract ID: $CONTRACT_ID" >&2
    exit 1
  fi
  echo "Deployed PulseGuard Contract ID: $CONTRACT_ID"
fi

register_tri_asset() {
  local asset_json="$1"
  local sym="$2"
  local cl_id="$3"
  local max_stale="$4"
  local max_dev="$5"
  local min_p="$6"
  local max_p="$7"

  echo "Registering $asset_json (Chainlink 18-dec + RedStone 8-dec + Reflector 14-dec)..."
  stellar contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$KEY_NAME" \
    --network testnet \
    -- register_asset \
    --asset "$asset_json" \
    --sources "[
      {\"contract\":\"$CHAINLINK_PROXY\",\"kind\":{\"ChainlinkProxy\":\"$cl_id\"},\"source_decimals\":18,\"label\":\"CLINK\"},
      {\"contract\":\"$REDSTONE_MULTI\",\"kind\":{\"RedStoneMulti\":\"$sym\"},\"source_decimals\":8,\"label\":\"RSTONE\"},
      {\"contract\":\"$REFLECTOR_EXT\",\"kind\":{\"Sep40\":{\"Other\":\"$sym\"}},\"source_decimals\":14,\"label\":\"REFL\"}
    ]" \
    --policy "{\"max_staleness_secs\":$max_stale,\"max_deviation_bps\":$max_dev,\"min_quorum\":2,\"min_price\":\"$min_p\",\"max_price\":\"$max_p\"}"
}

# Register 4 live tri-oracle Asset::Other feeds (USDC has [$0.90, $1.10] hard bounds)
register_tri_asset '{"Other":"BTC"}'  "BTC"  "$CL_BTC"  86400 300 0 0
register_tri_asset '{"Other":"ETH"}'  "ETH"  "$CL_ETH"  86400 300 0 0
register_tri_asset '{"Other":"XLM"}'  "XLM"  "$CL_XLM"  86400 350 0 0
register_tri_asset '{"Other":"USDC"}' "USDC" "$CL_USDC" 86400 200 90000000000000 110000000000000

# Register 2 Blend v2-compatible Asset::Stellar(SAC) feeds
register_tri_asset "{\"Stellar\":\"$XLM_SAC\"}"  "XLM"  "$CL_XLM"  86400 350 0 0
register_tri_asset "{\"Stellar\":\"$USDC_SAC\"}" "USDC" "$CL_USDC" 86400 200 90000000000000 110000000000000

# Register dual-oracle EURC/USD peg monitor (Reflector Crypto EURC vs Reflector FX EUR)
echo "Registering EURC/USD dual-oracle peg feed (Reflector Crypto EURC + Reflector FX EUR)..."
stellar contract invoke \
  --id "$CONTRACT_ID" \
  --source-account "$KEY_NAME" \
  --network testnet \
  -- register_asset \
  --asset '{"Other":"EURC"}' \
  --sources "[
    {\"contract\":\"$REFLECTOR_EXT\",\"kind\":{\"Sep40\":{\"Other\":\"EURC\"}},\"source_decimals\":14,\"label\":\"REFL\"},
    {\"contract\":\"$REFLECTOR_FX\",\"kind\":{\"Sep40\":{\"Other\":\"EUR\"}},\"source_decimals\":14,\"label\":\"REFLFX\"}
  ]" \
  --policy '{"max_staleness_secs":86400,"max_deviation_bps":200,"min_quorum":2,"min_price":"85000000000000","max_price":"135000000000000"}'

echo "Recording live guarded quotes on-chain (emitting QuoteRecorded events)..."
for asset_json in '{"Other":"BTC"}' '{"Other":"ETH"}' '{"Other":"XLM"}' '{"Other":"USDC"}' '{"Other":"EURC"}' "{\"Stellar\":\"$XLM_SAC\"}" "{\"Stellar\":\"$USDC_SAC\"}"; do
  stellar contract invoke \
    --id "$CONTRACT_ID" \
    --source-account "$KEY_NAME" \
    --network testnet \
    -- record_quote \
    --asset "$asset_json"
done

echo "Deploying GuardedLendingConsumer companion demo contract..."
DEMO_OUT="$(stellar contract deploy \
  --wasm "$DEMO_WASM_PATH" \
  --source-account "$KEY_NAME" \
  --network testnet \
  -- \
  --oracle "$CONTRACT_ID" \
  --collateral_token "$USDC_SAC" \
  --max_ltv_bps 7500 2>&1)"
echo "$DEMO_OUT"
DEMO_ID="$(printf '%s\n' "$DEMO_OUT" | tail -n 1 | tr -d '[:space:]')"
if [[ ! "$DEMO_ID" =~ ^C[A-Z2-7]{55}$ ]]; then
  echo "ERROR: Invalid deployed GuardedLendingConsumer Contract ID: $DEMO_ID" >&2
  exit 1
fi
echo "Deployed GuardedLendingConsumer Contract ID: $DEMO_ID"

WASM_SHA256="$(shasum -a 256 "$WASM_PATH" | awk '{print $1}')"
DEMO_WASM_SHA256="$(shasum -a 256 "$DEMO_WASM_PATH" | awk '{print $1}')"

mkdir -p deployments
cat > deployments/testnet.json <<EOF
{
  "network": "testnet",
  "version": "0.2.0",
  "network_passphrase": "Test SDF Network ; September 2015",
  "rpc_url": "https://soroban-testnet.stellar.org",
  "contract_id": "$CONTRACT_ID",
  "lending_demo_contract_id": "$DEMO_ID",
  "live_dashboard_url": "https://pulseguard.pages.dev",
  "wasm_sha256": "$WASM_SHA256",
  "lending_demo_wasm_sha256": "$DEMO_WASM_SHA256",
  "admin": "$ADMIN_ADDR",
  "decimals": 14,
  "resolution": 300,
  "upstream_oracles": {
    "chainlink_proxy": "$CHAINLINK_PROXY",
    "redstone_multi": "$REDSTONE_MULTI",
    "reflector_external": "$REFLECTOR_EXT",
    "reflector_fx": "$REFLECTOR_FX"
  },
  "stellar_sac_assets": {
    "XLM": "$XLM_SAC",
    "USDC": "$USDC_SAC"
  },
  "assets": ["BTC", "ETH", "XLM", "USDC", "EURC", "Stellar(XLM_SAC)", "Stellar(USDC_SAC)"]
}
EOF

echo "Saved deployments/testnet.json"
