import {
  Account,
  BASE_FEE,
  Contract,
  TransactionBuilder,
  nativeToScVal,
  scValToNative,
  xdr,
} from "@stellar/stellar-sdk";
import { rpc } from "@stellar/stellar-sdk";
import type { AppEnv } from "./env";

export type AssetSymbol = "BTC" | "ETH" | "XLM" | "USDC";

export interface SourceReadingView {
  label: string;
  contract: string;
  rawPrice: bigint;
  normalizedPrice: bigint;
  timestamp: number;
  ageSecs: number;
  status: string;
}

export interface GuardedQuoteView {
  asset: AssetSymbol;
  price: bigint;
  timestamp: number;
  decimals: number;
  spreadBps: number;
  healthyCount: number;
  configuredCount: number;
  circuitOpen: boolean;
  tripReason: string;
  readings: SourceReadingView[];
}

function buildAssetScVal(sym: AssetSymbol): xdr.ScVal {
  return xdr.ScVal.scvVec([
    xdr.ScVal.scvSymbol("Other"),
    xdr.ScVal.scvSymbol(sym),
  ]);
}

function normalizeStatus(raw: unknown): string {
  if (typeof raw === "string") return raw;
  if (Array.isArray(raw) && typeof raw[0] === "string") return raw[0];
  return "Unknown";
}

function parseQuote(asset: AssetSymbol, raw: Record<string, unknown>): GuardedQuoteView {
  const readingsRaw = Array.isArray(raw.readings) ? raw.readings : [];
  const readings: SourceReadingView[] = readingsRaw.map((item) => {
    const r = item as Record<string, unknown>;
    return {
      label: String(r.label ?? "?"),
      contract: String(r.contract ?? ""),
      rawPrice: BigInt((r.raw_price as bigint | number | string) ?? 0),
      normalizedPrice: BigInt((r.normalized_price as bigint | number | string) ?? 0),
      timestamp: Number(r.timestamp ?? 0),
      ageSecs: Number(r.age_secs ?? 0),
      status: normalizeStatus(r.status),
    };
  });

  return {
    asset,
    price: BigInt((raw.price as bigint | number | string) ?? 0),
    timestamp: Number(raw.timestamp ?? 0),
    decimals: Number(raw.decimals ?? 14),
    spreadBps: Number(raw.spread_bps ?? 0),
    healthyCount: Number(raw.healthy_count ?? 0),
    configuredCount: Number(raw.configured_count ?? 0),
    circuitOpen: Boolean(raw.circuit_open),
    tripReason: String(raw.trip_reason ?? "UNKNOWN"),
    readings,
  };
}

async function simulateRead(
  env: AppEnv,
  method: string,
  args: xdr.ScVal[],
): Promise<unknown> {
  const server = new rpc.Server(env.VITE_RPC_URL);
  const contract = new Contract(env.VITE_CONTRACT_ID);
  const dummyAccount = new Account(env.VITE_SIM_SOURCE, "0");

  const tx = new TransactionBuilder(dummyAccount, {
    fee: BASE_FEE,
    networkPassphrase: env.VITE_NETWORK_PASSPHRASE,
  })
    .addOperation(contract.call(method, ...args))
    .setTimeout(30)
    .build();

  const sim = await server.simulateTransaction(tx);
  if (!rpc.Api.isSimulationSuccess(sim) || !sim.result?.retval) {
    const errMsg = rpc.Api.isSimulationError(sim) ? sim.error : "Simulation failed";
    throw new Error(errMsg);
  }
  return scValToNative(sim.result.retval);
}

export async function fetchGuardedQuote(
  env: AppEnv,
  asset: AssetSymbol,
): Promise<GuardedQuoteView> {
  const raw = (await simulateRead(env, "guarded_quote", [
    buildAssetScVal(asset),
  ])) as Record<string, unknown>;
  return parseQuote(asset, raw);
}

export async function simulateAttackOnChain(
  env: AppEnv,
  asset: AssetSymbol,
  sourceIdx: number,
  spoofedPrice14: bigint,
  spoofedAgeSecs: number,
): Promise<GuardedQuoteView> {
  const raw = (await simulateRead(env, "simulate_attack", [
    buildAssetScVal(asset),
    nativeToScVal(sourceIdx, { type: "u32" }),
    nativeToScVal(spoofedPrice14, { type: "i128" }),
    nativeToScVal(BigInt(spoofedAgeSecs), { type: "u64" }),
  ])) as Record<string, unknown>;
  return parseQuote(asset, raw);
}

export function formatFixedPrice(value: bigint, decimals: number): string {
  if (value <= 0n) return "$0.00";
  const scale = 10n ** BigInt(decimals);
  const whole = value / scale;
  const frac = (value % scale).toString().padStart(decimals, "0");
  const precision = whole >= 100n ? 2 : whole >= 1n ? 4 : 6;
  return `$${whole.toLocaleString("en-US")}.${frac.slice(0, precision)}`;
}
