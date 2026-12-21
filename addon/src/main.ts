import { world, system } from "@minecraft/server";
import { WebSocket } from "@minecraft/server-net";
import {
  encodeDeltaBatch,
  encodeHeartbeat,
  encodePlayerSnapshot,
  encodeWorldInfo,
  MAX_DELTAS_PER_BATCH,
  MIN_TOKEN_LENGTH,
  parseClientRequest,
  parseSeed,
  type BlockDelta,
  type PlayerSnapshotEntry,
} from "./protocol.ts";
import { chunkDeltas, DeltaBacklog, DeltaQueue } from "./queue.ts";

/** Ajuste local do addon. Nunca commite um token real. */
export const CONFIG = {
  relayUrl: "ws://127.0.0.1:8787/addon",
  token: "",
  serverName: "Servidor Basalt",
  bedrockVersion: "1.26.70",
  heartbeatIntervalMs: 15_000,
  snapshotIntervalMs: 2_000,
  flushIntervalMs: 1_000,
  queueCapacity: 4096,
  reconnectInitialMs: 1_000,
  reconnectMaxMs: 30_000,
};

const TICK_TICKS = 20; // 1 s
const tickIntervalMs = TICK_TICKS * 50;

const queue = new DeltaQueue(CONFIG.queueCapacity);
const backlog = new DeltaBacklog(CONFIG.queueCapacity);
let socket: WebSocket | null = null;
let seedLiteral: string | null = null;
let lastOpenAt = 0;
let lastHeartbeatAt = 0;
let lastSnapshotAt = 0;
let lastFlushAt = 0;
let nextConnectAt = 0;
let backoffMs = CONFIG.reconnectInitialMs;
let warnedConfig = false;

function now(): number {
  return Date.now();
}

function configProblem(): string | null {
  if (CONFIG.token.length < MIN_TOKEN_LENGTH) {
    return "token do relay ausente ou curto (mínimo 16 caracteres)";
  }
  if (!/^wss?:\/\//.test(CONFIG.relayUrl)) {
    return "relayUrl precisa começar com ws:// ou wss://";
  }
  return null;
}

function send(raw: string): void {
  if (!socket || socket.readyState !== WebSocket.OPEN) {
    throw new Error("socket fechado");
  }
  socket.send(raw);
}

function snapshotPlayers(): PlayerSnapshotEntry[] {
  return world.getPlayers().map((player) => {
    const rotation = player.getRotation();
    return {
      id: player.xuid || player.id,
      name: player.name,
      dimension: player.dimension.id,
      x: player.location.x,
      y: player.location.y,
      z: player.location.z,
      yaw: rotation.y,
    };
  });
}

function sendWorldInfo(): void {
  if (seedLiteral === null) {
    return;
  }
  send(
    encodeWorldInfo(
      seedLiteral,
      {
        serverName: CONFIG.serverName,
        bedrockVersion: CONFIG.bedrockVersion,
      },
      now(),
    ),
  );
}

function pushDelta(dimension: string, pos: { x: number; y: number; z: number }, blockId: string): void {
  if (blockId === "") {
    return;
  }
  const delta: BlockDelta = {
    dimension,
    pos: { x: Math.floor(pos.x), y: Math.floor(pos.y), z: Math.floor(pos.z) },
    block_id: blockId,
    updated_at_ms: now(),
  };
  queue.push(delta);
  backlog.push(delta);
}

/** Reenvia o estado combinado com o pedido: world_info, snapshot e deltas após o cursor. */
function resendState(sinceTimestampMs: number | null): void {
  sendWorldInfo();
  send(encodePlayerSnapshot(snapshotPlayers(), now()));
  if (sinceTimestampMs === null) {
    return;
  }
  for (const chunk of chunkDeltas(backlog.since(sinceTimestampMs), MAX_DELTAS_PER_BATCH)) {
    send(encodeDeltaBatch(chunk, now()));
  }
}

function registerBlockEvents(): void {
  const events = world.afterEvents;
  events.playerPlaceBlock.subscribe((event) => {
    pushDelta(event.dimension.id, event.block.location, event.block.typeId);
  });
  events.playerBreakBlock.subscribe((event) => {
    // Depois de quebrar, a posição fica vazia; as typings completas expõem o bloco
    // original em brokenBlockPermutation, que o subset local não declara.
    pushDelta(event.dimension.id, event.block.location, "minecraft:air");
  });
  events.blockExplode.subscribe((event) => {
    pushDelta(event.dimension.id, event.block.location, event.block.typeId);
  });
  events.pistonActivate.subscribe((event) => {
    pushDelta(event.dimension.id, event.block.location, event.block.typeId);
  });
  events.blockSpread.subscribe((event) => {
    pushDelta(event.dimension.id, event.block.location, event.block.typeId);
  });
  events.liquidFlow.subscribe((event) => {
    pushDelta(event.dimension.id, event.block.location, event.block.typeId);
  });
}

function flushDeltas(at: number): void {
  if (queue.size === 0 || !socket || socket.readyState !== WebSocket.OPEN) {
    return;
  }
  if (at - lastFlushAt < CONFIG.flushIntervalMs) {
    return;
  }
  lastFlushAt = at;
  while (queue.size > 0) {
    const deltas = queue.drain(MAX_DELTAS_PER_BATCH);
    try {
      send(encodeDeltaBatch(deltas, now()));
    } catch (error) {
      for (const delta of deltas) {
        queue.push(delta);
      }
      console.warn(`[basalt-map] falha ao enviar deltas: ${String(error)}`);
      socket?.close();
      return;
    }
  }
}

function connect(at: number): void {
  if (socket) {
    return;
  }
  const problem = configProblem();
  if (problem !== null) {
    if (!warnedConfig) {
      warnedConfig = true;
      console.warn(`[basalt-map] addon desativado: ${problem}`);
    }
    return;
  }
  try {
    const ws = new WebSocket(CONFIG.relayUrl, {
      headers: { Authorization: `Bearer ${CONFIG.token}` },
    });
    socket = ws;
    ws.onopen = () => {
      lastOpenAt = at;
      lastHeartbeatAt = at;
      lastSnapshotAt = at;
      backoffMs = CONFIG.reconnectInitialMs;
      try {
        sendWorldInfo();
        send(encodePlayerSnapshot(snapshotPlayers(), now()));
      } catch (error) {
        console.warn(`[basalt-map] falha no handshake do relay: ${String(error)}`);
        ws.close();
      }
    };
    ws.onmessage = (event) => {
      const request = parseClientRequest(event.data);
      if (request === null) {
        return;
      }
      try {
        if (request.kind === "hello") {
          resendState(request.sinceTimestampMs);
        } else {
          resendState(null);
        }
      } catch (error) {
        console.warn(`[basalt-map] falha ao reenviar estado: ${String(error)}`);
      }
    };
    ws.onclose = () => {
      socket = null;
      nextConnectAt = now() + backoffMs;
      backoffMs = Math.min(backoffMs * 2, CONFIG.reconnectMaxMs);
    };
    ws.onerror = () => {
      console.warn("[basalt-map] erro no WebSocket do relay");
    };
  } catch (error) {
    socket = null;
    nextConnectAt = at + backoffMs;
    backoffMs = Math.min(backoffMs * 2, CONFIG.reconnectMaxMs);
    console.warn(`[basalt-map] não foi possível abrir o relay: ${String(error)}`);
  }
}

function tick(): void {
  const at = now();
  if (!socket && at >= nextConnectAt) {
    connect(at);
  }
  if (!socket || socket.readyState !== WebSocket.OPEN) {
    return;
  }
  flushDeltas(at);
  if (at - lastHeartbeatAt >= CONFIG.heartbeatIntervalMs) {
    lastHeartbeatAt = at;
    try {
      send(encodeHeartbeat(now()));
    } catch (error) {
      console.warn(`[basalt-map] falha no heartbeat: ${String(error)}`);
      socket.close();
      return;
    }
  }
  if (at - lastSnapshotAt >= CONFIG.snapshotIntervalMs) {
    lastSnapshotAt = at;
    try {
      send(encodePlayerSnapshot(snapshotPlayers(), now()));
    } catch (error) {
      console.warn(`[basalt-map] falha no snapshot de jogadores: ${String(error)}`);
      socket.close();
    }
  }
  // Mantém o relógio de abertura coerente mesmo se o callback onopen atrasar.
  if (lastOpenAt > at) {
    lastOpenAt = at;
  }
}

function boot(): void {
  try {
    seedLiteral = parseSeed(world.seed);
  } catch (error) {
    console.warn(`[basalt-map] seed inválida: ${String(error)}`);
    return;
  }
  registerBlockEvents();
  system.runInterval(tick, TICK_TICKS);
  void tickIntervalMs;
}

boot();
