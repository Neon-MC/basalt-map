import { test } from "node:test";
import assert from "node:assert/strict";
import {
  encodeDeltaBatch,
  encodeHeartbeat,
  encodePlayerSnapshot,
  encodeWorldInfo,
  MAX_DELTAS_PER_BATCH,
  parseClientRequest,
  parseSeed,
} from "../src/protocol.ts";
import { DeltaQueue } from "../src/queue.ts";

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

test("parseClientRequest reconhece hello e request_snapshot", () => {
  assert.equal(parseClientRequest('{"version":1,"payload":{"type":"hello"}}'), "resend");
  assert.equal(parseClientRequest('{"version":1,"payload":{"type":"request_snapshot"}}'), "resend");
  assert.equal(parseClientRequest('{"version":1,"payload":{"type":"heartbeat"}}'), null);
  assert.equal(parseClientRequest("não é json"), null);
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
