//! Codificação das mensagens do protocolo v1 (docs/protocol.md) sem perder precisão
//! na seed de 64 bits: `world.seed` é string e precisa sair como número JSON inteiro.

export const PROTOCOL_VERSION = 1;
export const MAX_DELTAS_PER_BATCH = 1024;
export const MAX_FRAME_BYTES = 1024 * 1024;
export const MIN_TOKEN_LENGTH = 16;

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;

export interface Position {
  x: number;
  y: number;
  z: number;
}

export interface BlockDelta {
  dimension: string;
  pos: Position;
  block_id: string;
  updated_at_ms: number;
}

export interface PlayerSnapshotEntry {
  id: string;
  name: string;
  dimension: string;
  x: number;
  y: number;
  z: number;
  yaw: number;
}

export interface WorldInfoOptions {
  serverName: string;
  bedrockVersion: string;
  defaultDimension?: string;
}

/** Valida a seed textual do Basalt e devolve o literal decimal canônico (i64). */
export function parseSeed(raw: string): string {
  const trimmed = raw.trim();
  if (!/^-?\d+$/.test(trimmed)) {
    throw new Error("seed do mundo não é um inteiro de 64 bits");
  }
  const value = BigInt(trimmed);
  if (value < I64_MIN || value > I64_MAX) {
    throw new Error("seed do mundo fora do intervalo i64");
  }
  return value.toString();
}

function assertFrame(raw: string): string {
  const size = new TextEncoder().encode(raw).length;
  if (size > MAX_FRAME_BYTES) {
    throw new Error(`quadro grande demais: ${size} bytes`);
  }
  return raw;
}

export function encodeWorldInfo(seed: string, options: WorldInfoOptions, nowMs: number): string {
  const seedLiteral = parseSeed(seed);
  const dimension = options.defaultDimension ?? "minecraft:overworld";
  // Montado à mão só para inserir a seed como literal inteiro; o resto usa JSON.stringify.
  return assertFrame(
    `{"version":${PROTOCOL_VERSION},"timestamp_ms":${nowMs},"payload":{` +
      `"type":"world_info",` +
      `"server_name":${JSON.stringify(options.serverName)},` +
      `"seed":${seedLiteral},` +
      `"default_dimension":${JSON.stringify(dimension)},` +
      `"bedrock_version":${JSON.stringify(options.bedrockVersion)}}}`,
  );
}

export function encodeDeltaBatch(deltas: BlockDelta[], nowMs: number): string {
  if (deltas.length === 0) {
    throw new Error("delta_batch vazio");
  }
  if (deltas.length > MAX_DELTAS_PER_BATCH) {
    throw new Error(`lote grande demais: ${deltas.length} deltas`);
  }
  return assertFrame(
    JSON.stringify({
      version: PROTOCOL_VERSION,
      timestamp_ms: nowMs,
      payload: { type: "delta_batch", deltas },
    }),
  );
}

export function encodePlayerSnapshot(players: PlayerSnapshotEntry[], nowMs: number): string {
  return assertFrame(
    JSON.stringify({
      version: PROTOCOL_VERSION,
      timestamp_ms: nowMs,
      payload: { type: "player_snapshot", players },
    }),
  );
}

export function encodeHeartbeat(nowMs: number): string {
  return assertFrame(
    JSON.stringify({
      version: PROTOCOL_VERSION,
      timestamp_ms: nowMs,
      payload: { type: "heartbeat" },
    }),
  );
}

/** Interpreta uma mensagem recebida do relay (hello/request_snapshot do app). */
export function parseClientRequest(raw: string): "resend" | null {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof value !== "object" || value === null) {
    return null;
  }
  const payload = (value as { payload?: unknown }).payload;
  if (typeof payload !== "object" || payload === null) {
    return null;
  }
  const type = (payload as { type?: unknown }).type;
  return type === "hello" || type === "request_snapshot" ? "resend" : null;
}
