#!/usr/bin/env bash
set -euo pipefail

# One-command judge & developer verifier against the live Stellar Testnet deployment.
# Uses read-only simulation (`--send=no`) so no secrets or funded keys are required.

CONTRACT_ID="${PULSEGUARD_CONTRACT_ID:-}"
if [[ -z "$CONTRACT_ID" && -f "deployments/testnet.json" ]]; then
  CONTRACT_ID="$(python3 -c 'import json; print(json.load(open("deployments/testnet.json"))["contract_id"])')"
fi

if [[ -z "$CONTRACT_ID" ]]; then
  echo "Set PULSEGUARD_CONTRACT_ID or deploy first with ./scripts/deploy-testnet.sh" >&2
  exit 1
fi

SOURCE_ACCOUNT="${STELLAR_SIM_SOURCE:-GB3JITCSGW4QXKCYVSKCTTYHWBWH7HZ4G3H3LFHRPE6TVPO4Z74UGXKU}"

echo "=== PulseGuard Live Testnet Verification ==="
echo "Contract ID: $CONTRACT_ID"
echo ""

echo "1) SEP-40 Metadata (decimals / resolution / base / assets):"
stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- decimals
stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- resolution
stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- assets

for sym in BTC ETH XLM USDC; do
  echo ""
  echo "2) Live Tri-Oracle Guarded Quote ($sym/USD) [Chainlink + RedStone + Reflector]:"
  stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- guarded_quote --asset "{\"Other\":\"$sym\"}"
  echo "   Drop-in SEP-40 lastprice($sym):"
  stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- lastprice --asset "{\"Other\":\"$sym\"}"
done

echo ""
echo "3) Live On-Chain Attack Simulation — Replaying 100x YieldBlox Spike on Reflector (source_idx=2) for BTC:"
stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- \
  simulate_attack --asset '{"Other":"BTC"}' --source_idx 2 --spoofed_price 500000000000000000000 --spoofed_age_secs 5

echo ""
echo '4) Live On-Chain Hard-Bound Simulation — Replaying $100.00 Spike on USDC (hard cap [$0.90, $1.10]):'
stellar contract invoke --id "$CONTRACT_ID" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- \
  simulate_attack --asset '{"Other":"USDC"}' --source_idx 2 --spoofed_price 10000000000000000 --spoofed_age_secs 5

echo ""
echo "All live Stellar Testnet verification checks completed."
