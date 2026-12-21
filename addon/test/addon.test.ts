import { test } from "node:test";
import assert from "node:assert/strict";
import {
  encodeDeltaBatch,
  encodeHeartbeat,
  encodePlayerSnapshot,
  encodeWorldInfo,
  MAX_DELTAS_PER_BATCH,
  MAX_FRAME_BYTES,
  parseClientRequest,
  parseSeed,
} from "../src/protocol.ts";
import { chunkDeltas, DeltaBacklog, DeltaQueue } from "../src/queue.ts";

test("parseSeed valida e normaliza inteiro de 64 bits", () => {
  assert.equal(parseSeed("  -123456789  "), "-123456789");
  assert.equal(parseSeed("9223372036854775807"), "9223372036854775807");
  assert.equal(parseSeed("-9223372036854775808"), "-9223372036854775808");
  assert.throws(() => parseSeed("9223372036854775808"));
  assert.throws(() => parseSeed("abc"));
  assert.throws(() => parseSeed("1.5"));
});

test("world_info preserva a seed de 64 bits sem perda de precisão", () => {
  const raw = encodeWorldInfo(
    "9007199254740993",
    { serverName: "Mundo \"teste\"", bedrockVersion: "1.26.70" },
    1_700_000_000_000,
  );
  assert.ok(raw.includes(`"seed":9007199254740993,`));
  const decoded = JSON.parse(raw);
  assert.equal(decoded.version, 1);
  assert.equal(decoded.payload.type, "world_info");
  assert.equal(decoded.payload.server_name, 'Mundo "teste"');
  assert.equal(decoded.payload.default_dimension, "minecraft:overworld");
});

test("delta_batch respeita limite de 1024 deltas e rejeita vazio", () => {
  const delta = (i: number) => ({
    dimension: "minecraft:overworld",
    pos: { x: i, y: 64, z: 0 },
    block_id: "minecraft:stone",
    updated_at_ms: i,
  });
  const raw = encodeDeltaBatch(Array.from({ length: 3 }, (_, i) => delta(i)), 5);
  assert.equal(JSON.parse(raw).payload.deltas.length, 3);
  assert.throws(() => encodeDeltaBatch([], 5));
  assert.throws(() =>
    encodeDeltaBatch(Array.from({ length: MAX_DELTAS_PER_BATCH + 1 }, (_, i) => delta(i)), 5),
  );
});

test("heartbeat e player_snapshot seguem o envelope v1", () => {
  assert.deepEqual(JSON.parse(encodeHeartbeat(10)).payload, { type: "heartbeat" });
  const raw = encodePlayerSnapshot(
    [{ id: "1", name: "Steve", dimension: "minecraft:overworld", x: 1, y: 2, z: 3, yaw: 90 }],
    11,
  );
  const decoded = JSON.parse(raw);
  assert.equal(decoded.payload.type, "player_snapshot");
  assert.equal(decoded.payload.players[0].name, "Steve");
});

test("parseClientRequest valida versão, token e cursor", () => {
  const token = "bm_secret_token_123456";
  assert.deepEqual(
    parseClientRequest(JSON.stringify({ version: 1, payload: { type: "hello", token } })),
    { kind: "hello", sinceTimestampMs: null },
  );
  assert.deepEqual(
    parseClientRequest(
      JSON.stringify({ version: 1, payload: { type: "hello", token, since_timestamp_ms: 42 } }),
    ),
    { kind: "hello", sinceTimestampMs: 42 },
  );
  assert.deepEqual(
    parseClientRequest(JSON.stringify({ version: 1, payload: { type: "request_snapshot" } })),
    { kind: "request_snapshot" },
  );
  // Versão errada, token curto/ausente, cursor inválido e outros tipos são ignorados.
  assert.equal(
    parseClientRequest(JSON.stringify({ version: 2, payload: { type: "hello", token } })),
    null,
  );
  assert.equal(
    parseClientRequest(JSON.stringify({ version: 1, payload: { type: "hello", token: "curto" } })),
    null,
  );
  assert.equal(
    parseClientRequest(JSON.stringify({ version: 1, payload: { type: "hello" } })),
    null,
  );
  assert.equal(
    parseClientRequest(
      JSON.stringify({ version: 1, payload: { type: "hello", token, since_timestamp_ms: -1 } }),
    ),
    null,
  );
  assert.equal(
    parseClientRequest(JSON.stringify({ version: 1, payload: { type: "heartbeat" } })),
    null,
  );
  assert.equal(parseClientRequest("não é json"), null);
});

test("encodeWorldInfo rejeita quadro acima de 1 MiB", () => {
  assert.throws(() =>
    encodeWorldInfo("1", { serverName: "x".repeat(MAX_FRAME_BYTES), bedrockVersion: "1.26.70" }, 1),
  );
});

test("DeltaQueue coalesce por posição e descarta o mais antigo quando cheia", () => {
  const queue = new DeltaQueue(2);
  const make = (x: number, ms: number, block: string) => ({
    dimension: "minecraft:overworld",
    pos: { x, y: 64, z: 0 },
    block_id: block,
    updated_at_ms: ms,
  });
  queue.push(make(1, 10, "minecraft:dirt"));
  queue.push(make(2, 20, "minecraft:stone"));
  queue.push(make(1, 30, "minecraft:gold_block"));
  assert.equal(queue.size, 2);
  const drained = queue.drain(10);
  assert.deepEqual(
    drained.map((d) => `${d.pos.x}:${d.block_id}`),
    ["2:minecraft:stone", "1:minecraft:gold_block"],
  );
  // Delta mais antigo para a mesma posição é ignorado.
  queue.push(make(3, 40, "minecraft:sand"));
  queue.push(make(3, 35, "minecraft:gravel"));
  queue.push(make(4, 50, "minecraft:dirt"));
  assert.equal(queue.dropped, 0);
  assert.deepEqual(queue.drain(1).map((d) => d.pos.x), [3]);
  assert.deepEqual(queue.drain(10).map((d) => d.pos.x), [4]);

  const limited = new DeltaQueue(2);
  limited.push(make(1, 1, "a"));
  limited.push(make(2, 2, "b"));
  limited.push(make(3, 3, "c"));
  assert.equal(limited.size, 2);
  assert.equal(limited.dropped, 1);
  assert.deepEqual(limited.drain(10).map((d) => d.pos.x), [2, 3]);
});

test("DeltaBacklog guarda a versão mais nova por posição e filtra pelo cursor", () => {
  const make = (x: number, ms: number, block: string) => ({
    dimension: "minecraft:overworld",
    pos: { x, y: 64, z: 0 },
    block_id: block,
    updated_at_ms: ms,
  });
  const backlog = new DeltaBacklog(2);
  backlog.push(make(1, 10, "minecraft:dirt"));
  backlog.push(make(2, 20, "minecraft:stone"));
  backlog.push(make(1, 30, "minecraft:gold_block"));
  assert.equal(backlog.size, 2);
  // A posição 1 foi atualizada: só a versão de ms 30 interessa.
  assert.deepEqual(
    backlog.since(15).map((d) => `${d.pos.x}:${d.block_id}:${d.updated_at_ms}`),
    ["2:minecraft:stone:20", "1:minecraft:gold_block:30"],
  );
  assert.deepEqual(backlog.since(30), []);
  assert.deepEqual(backlog.since(null), []);
  // Delta mais antigo para a mesma posição é ignorado.
  backlog.push(make(1, 5, "minecraft:bedrock"));
  assert.equal(backlog.since(0).find((d) => d.pos.x === 1)?.block_id, "minecraft:gold_block");

  // Atualizar a posição 1 a torna a mais recente; na lotação sai a posição 2.
  backlog.push(make(3, 40, "minecraft:sand"));
  assert.deepEqual(
    backlog.since(0).map((d) => d.pos.x),
    [1, 3],
  );
});

test("chunkDeltas divide o backlog em lotes de no máximo 1024 sem perder nada", () => {
  const deltas = Array.from({ length: 2050 }, (_, i) => ({
    dimension: "minecraft:overworld",
    pos: { x: i, y: 64, z: 0 },
    block_id: "minecraft:stone",
    updated_at_ms: i,
  }));
  const chunks = chunkDeltas(deltas, MAX_DELTAS_PER_BATCH);
  assert.deepEqual(
    chunks.map((chunk) => chunk.length),
    [1024, 1024, 2],
  );
  assert.equal(chunks.flat().length, 2050);
  assert.throws(() => chunkDeltas(deltas, 0));
});
