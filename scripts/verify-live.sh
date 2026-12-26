#!/usr/bin/env bash
set -euo pipefail

# Read-only verifier against the live PulseGuard v0.2.0 deployment on Stellar Testnet.
# Uses read-only simulation (--send=no) with strict Python assertions; zero secrets needed.

export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
export STELLAR_NO_UPDATE_CHECK=1

CONTRACT_ID="${PULSEGUARD_CONTRACT_ID:-}"
DEMO_ID="${PULSEGUARD_LENDING_DEMO_ID:-}"
SOURCE_ACCOUNT="${STELLAR_SIM_SOURCE:-}"
XLM_SAC="CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC"
USDC_SAC="CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA"

if [[ -f "deployments/testnet.json" ]]; then
  eval "$(python3 - <<'PY'
import json
d = json.load(open("deployments/testnet.json"))
print(f'_C="{d.get("contract_id","")}"')
print(f'_D="{d.get("lending_demo_contract_id","")}"')
print(f'_A="{d.get("admin","")}"')
print(f'_X="{d.get("stellar_sac_assets",{}).get("XLM","")}"')
print(f'_U="{d.get("stellar_sac_assets",{}).get("USDC","")}"')
PY
)"
  CONTRACT_ID="${CONTRACT_ID:-$_C}"
  DEMO_ID="${DEMO_ID:-$_D}"
  SOURCE_ACCOUNT="${SOURCE_ACCOUNT:-$_A}"
  [[ -n "$_X" ]] && XLM_SAC="$_X"
  [[ -n "$_U" ]] && USDC_SAC="$_U"
fi

if [[ -z "$CONTRACT_ID" ]]; then
  echo "Set PULSEGUARD_CONTRACT_ID or deploy first with ./scripts/deploy-testnet.sh" >&2
  exit 1
fi
SOURCE_ACCOUNT="${SOURCE_ACCOUNT:-GAQF3C6L6OLE6FH5VGVSKHL6Q63YOK6SIOIJEDFHQ37YYBBSJWG62OBJ}"

invoke_ro() {
  stellar contract invoke --id "$1" --network testnet --source-account "$SOURCE_ACCOUNT" --send=no -- "${@:2}"
}

echo "=== PulseGuard v0.2.0 Live Testnet Verification ==="
echo "Contract ID:      $CONTRACT_ID"
echo "Lending Demo ID:  ${DEMO_ID:-<none>}"
echo ""

echo "1) SEP-40 Metadata (version / decimals / resolution / base / assets):"
VER="$(invoke_ro "$CONTRACT_ID" version)"
DEC="$(invoke_ro "$CONTRACT_ID" decimals)"
RES="$(invoke_ro "$CONTRACT_ID" resolution)"
BASE="$(invoke_ro "$CONTRACT_ID" base)"
ASSETS="$(invoke_ro "$CONTRACT_ID" assets)"
echo "   version=$VER decimals=$DEC resolution=$RES base=$BASE"
echo "   assets=$ASSETS"

python3 - "$VER" "$DEC" "$RES" "$BASE" "$ASSETS" <<'PY'
import json, sys
assert int(sys.argv[1]) == 2, f"expected version 2, got {sys.argv[1]}"
assert int(sys.argv[2]) == 14, f"expected decimals 14, got {sys.argv[2]}"
assert int(sys.argv[3]) == 300, f"expected resolution 300, got {sys.argv[3]}"
assert json.loads(sys.argv[4]) == {"Other": "USD"}, f"unexpected base: {sys.argv[4]}"
assets = json.loads(sys.argv[5])
assert len(assets) >= 7, f"expected >=7 assets (incl. EURC & SAC keys), got {len(assets)}"
PY

echo ""
echo "2) Live Multi-Oracle Guarded Quotes (BTC/ETH/XLM/USDC Tri-Oracle + EURC Crypto-vs-FX Peg):"
for sym in BTC ETH XLM USDC EURC; do
  Q="$(invoke_ro "$CONTRACT_ID" guarded_quote --asset "{\"Other\":\"$sym\"}")"
  LP="$(invoke_ro "$CONTRACT_ID" lastprice --asset "{\"Other\":\"$sym\"}")"
  echo "   $sym/USD -> $LP"
  python3 - "$sym" "$Q" "$LP" <<'PY'
import json, sys
sym, q, lp = sys.argv[1], json.loads(sys.argv[2]), json.loads(sys.argv[3])
assert q["circuit_open"] is False, f"{sym} circuit unexpectedly open: {q}"
assert q["healthy_count"] >= 2, f"{sym} quorum < 2: {q}"
assert lp is not None and int(lp["price"]) > 0, f"{sym} lastprice empty"
PY
done

echo ""
echo "3) Blend v2 Drop-In Asset::Stellar(SAC) Feeds + TWAP + Cross-Rate:"
for pair in "XLM:$XLM_SAC" "USDC:$USDC_SAC"; do
  name="${pair%%:*}"
  sac="${pair##*:}"
  Q="$(invoke_ro "$CONTRACT_ID" guarded_quote --asset "{\"Stellar\":\"$sac\"}")"
  LP="$(invoke_ro "$CONTRACT_ID" lastprice --asset "{\"Stellar\":\"$sac\"}")"
  TWAP="$(invoke_ro "$CONTRACT_ID" twap --asset "{\"Stellar\":\"$sac\"}" --records 5)"
  echo "   Stellar($name SAC) -> lastprice=$LP twap=$TWAP"
  python3 - "$name" "$Q" "$LP" "$TWAP" <<'PY'
import json, sys
name, q, lp, twap = sys.argv[1], json.loads(sys.argv[2]), json.loads(sys.argv[3]), json.loads(sys.argv[4])
assert q["circuit_open"] is False, f"Stellar({name}) circuit open"
assert lp is not None and int(lp["price"]) > 0
assert twap is not None and int(twap) > 0
PY
done

XRATE="$(invoke_ro "$CONTRACT_ID" x_last_price --base_asset '{"Other":"BTC"}' --quote_asset '{"Other":"XLM"}')"
echo "   x_last_price(BTC, XLM) -> $XRATE"
python3 - "$XRATE" <<'PY'
import json, sys
xr = json.loads(sys.argv[1])
assert xr is not None and int(xr["price"]) > 0, f"invalid x_last_price: {xr}"
PY

echo ""
echo "4) Live Attack Simulations:"
summarize() {
  python3 -c 'import json,sys; d=json.loads(sys.argv[1]); print("circuit_open=%s reason=%s healthy=%s/%s readings=%s" % (d["circuit_open"], d["trip_reason"], d["healthy_count"], d["configured_count"], [r["status"] for r in d["readings"]]))' "$1"
}
S1="$(invoke_ro "$CONTRACT_ID" simulate_attack --asset '{"Other":"BTC"}' --source_idx 2 --spoofed_price 500000000000000000000 --spoofed_age_secs 5)"
echo "   100x YieldBlox spike (1 oracle on BTC): $(summarize "$S1")"
python3 - "$S1" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["circuit_open"] is False and d["readings"][2]["status"] == "Outlier"
PY

S2="$(invoke_ro "$CONTRACT_ID" simulate_multi_attack --asset '{"Other":"BTC"}' --overrides '[{"source_idx":0,"spoofed_price":"500000000000000000000","spoofed_age_secs":5},{"source_idx":2,"spoofed_price":"1000000000000","spoofed_age_secs":5}]')"
echo "   2-oracle quorum loss (BTC):             $(summarize "$S2")"
python3 - "$S2" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["circuit_open"] is True
PY

S3="$(invoke_ro "$CONTRACT_ID" simulate_attack --asset '{"Other":"USDC"}' --source_idx 2 --spoofed_price 50000000000000 --spoofed_age_secs 5)"
echo "   \$0.50 USDC depeg (floor \$0.90):        $(summarize "$S3")"
python3 - "$S3" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["readings"][2]["status"] == "OutOfBounds"
PY

S4="$(invoke_ro "$CONTRACT_ID" simulate_attack --asset '{"Other":"EURC"}' --source_idx 0 --spoofed_price 70000000000000 --spoofed_age_secs 5)"
echo "   \$0.70 EURC vs FX depeg (2/2 quorum):   $(summarize "$S4")"
python3 - "$S4" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["circuit_open"] is True and d["readings"][0]["status"] == "OutOfBounds"
PY

if [[ -n "$DEMO_ID" ]]; then
  echo ""
  echo "5) Live GuardedLendingConsumer (Blend v2 Asset::Stellar(USDC_SAC) Consumer):"
  BP="$(invoke_ro "$DEMO_ID" check_borrow_power --collateral_amount 10000000000000)"
  CMP="$(invoke_ro "$DEMO_ID" simulate_yieldblox_comparison --collateral_amount 10000000000000 --spoofed_price 10000000000000000)"
  echo "   check_borrow_power(1,000,000 USDC) -> $BP"
  echo "   simulate_yieldblox_comparison      -> $CMP"
  python3 - "$BP" "$CMP" <<'PY'
import json, sys
bp, cmp = json.loads(sys.argv[1]), json.loads(sys.argv[2])
assert int(bp["max_borrow_usd"]) > 0
assert int(cmp["exploit_prevented_usd"]) > 0
PY
fi

echo ""
echo "All live PulseGuard v0.2.0 Stellar Testnet verification assertions PASSED."
