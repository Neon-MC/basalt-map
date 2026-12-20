import type { BlockDelta } from "./protocol.ts";

/**
 * Fila de deltas com limite de capacidade e coalescência por posição.
 *
 * Se a mesma posição muda várias vezes antes do envio, só o delta mais novo fica.
 * Quando a fila está cheia, o delta mais antigo é descartado e contabilizado.
 */
export class DeltaQueue {
  private readonly entries = new Map<string, BlockDelta>();
  private readonly capacity: number;
  private droppedCount = 0;

  constructor(capacity: number) {
    if (!Number.isInteger(capacity) || capacity <= 0) {
      throw new Error("capacidade da fila precisa ser positiva");
    }
    this.capacity = capacity;
  }

  get size(): number {
    return this.entries.size;
  }

  get dropped(): number {
    return this.droppedCount;
  }

  push(delta: BlockDelta): void {
    const key = `${delta.dimension}:${delta.pos.x},${delta.pos.y},${delta.pos.z}`;
    const existing = this.entries.get(key);
    if (existing) {
      if (delta.updated_at_ms < existing.updated_at_ms) {
        return;
      }
      this.entries.delete(key);
    } else if (this.entries.size >= this.capacity) {
      const oldest = this.entries.keys().next();
      if (!oldest.done) {
        this.entries.delete(oldest.value);
        this.droppedCount += 1;
      }
    }
    this.entries.set(key, delta);
  }

  /** Remove e devolve até `max` deltas, dos mais antigos para os mais novos. */
  drain(max: number): BlockDelta[] {
    const out: BlockDelta[] = [];
    for (const [key, delta] of this.entries) {
      if (out.length >= max) {
        break;
      }
      out.push(delta);
      this.entries.delete(key);
    }
    return out;
  }

  clear(): void {
    this.entries.clear();
  }
}
