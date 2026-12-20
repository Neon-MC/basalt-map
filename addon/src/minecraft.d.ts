// Subset mínimo das APIs do Basalt usadas pelo addon.
// Baseado nas typings de 1.26.60 do repositório basalt-bds-software; mantido à mão
// para o typecheck rodar sem baixar as typings completas da Microsoft.

declare module "@minecraft/server" {
  export interface Vector3 {
    x: number;
    y: number;
    z: number;
  }

  export interface Block {
    readonly typeId: string;
    readonly location: Vector3;
  }

  export interface Dimension {
    readonly id: string;
  }

  export interface Player {
    readonly id: string;
    readonly name: string;
    readonly xuid: string;
    readonly dimension: Dimension;
    readonly location: Vector3;
    getRotation(): { x: number; y: number };
  }

  export interface BlockEvent {
    readonly block: Block;
    readonly dimension: Dimension;
  }

  export interface PlayerPlaceBlockAfterEvent extends BlockEvent {
    readonly player: Player;
  }

  export interface PlayerBreakBlockAfterEvent extends BlockEvent {
    readonly player: Player;
  }

  export interface BlockExplodeAfterEvent extends BlockEvent {}
  export interface PistonActivateAfterEvent extends BlockEvent {}
  export interface BlockSpreadAfterEvent extends BlockEvent {}
  export interface LiquidFlowAfterEvent extends BlockEvent {}

  export interface EventSignal<T> {
    subscribe(callback: (event: T) => void): (event: T) => void;
    unsubscribe(callback: (event: T) => void): void;
  }

  export interface WorldAfterEvents {
    readonly playerPlaceBlock: EventSignal<PlayerPlaceBlockAfterEvent>;
    readonly playerBreakBlock: EventSignal<PlayerBreakBlockAfterEvent>;
    readonly blockExplode: EventSignal<BlockExplodeAfterEvent>;
    readonly pistonActivate: EventSignal<PistonActivateAfterEvent>;
    readonly blockSpread: EventSignal<BlockSpreadAfterEvent>;
    readonly liquidFlow: EventSignal<LiquidFlowAfterEvent>;
  }

  export interface World {
    readonly seed: string;
    readonly afterEvents: WorldAfterEvents;
    getPlayers(): Player[];
  }

  export interface System {
    runInterval(callback: () => void, ticks: number): number;
    clearRun(runId: number): void;
  }

  export const world: World;
  export const system: System;
}

declare module "@minecraft/server-net" {
  export interface WebSocketOptions {
    headers?: Record<string, string>;
    protocols?: string | string[];
  }

  export interface WebSocketMessageEvent {
    readonly data: string;
  }

  export interface WebSocketCloseEvent {
    readonly code: number;
    readonly reason: string;
  }

  export class WebSocket {
    constructor(url: string, options?: WebSocketOptions);
    readonly readyState: number;
    onopen: (() => void) | null;
    onmessage: ((event: WebSocketMessageEvent) => void) | null;
    onclose: ((event: WebSocketCloseEvent) => void) | null;
    onerror: ((event: unknown) => void) | null;
    send(data: string): void;
    close(code?: number, reason?: string): void;
    static readonly OPEN: number;
  }
}
