//! Testes de integração do bridge WebSocket com clientes reais (tokio-tungstenite).

use std::time::Duration;

use bm_basalt_plugin::{
    BlockDelta, BlockPos, Bridge, BridgeConfig, Envelope, PlayerEntry, RunningBridge, ServerMessage,
};
use futures_util::{SinkExt, StreamExt};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "bm_secret_token_123456";
const SEED: i64 = 424_242_424_242;

type Client = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

fn test_config() -> BridgeConfig {
    let mut config = BridgeConfig::from_toml_str(&format!(
        r#"
listen = "127.0.0.1:0"
token = "{TOKEN}"
server_name = "Teste"
bedrock_version = "1.26.70"
max_history = 8
heartbeat_seconds = 60
flush_interval_ms = 10
max_connections = 4
"#
    ))
    .expect("config de teste válida");
    config.seed = SEED;
    config
}

fn start_bridge(config: BridgeConfig) -> (RunningBridge, bm_basalt_plugin::BridgeHandle) {
    let bridge = Bridge::new(config).expect("bridge");
    let handle = bridge.handle();
    let running = bridge.start().expect("start");
    (running, handle)
}

fn url(running: &RunningBridge) -> String {
    format!("ws://{}/ws", running.local_addr())
}

fn hello(token: &str, version: u16, since: Option<i64>) -> String {
    serde_json::json!({
        "version": version,
        "timestamp_ms": 1,
        "payload": {
            "type": "hello",
            "token": token,
            "since_timestamp_ms": since,
        }
    })
    .to_string()
}

fn request_snapshot() -> String {
    r#"{"version":1,"timestamp_ms":1,"payload":{"type":"request_snapshot"}}"#.to_string()
}

fn player(name: &str) -> PlayerEntry {
    PlayerEntry {
        id: format!("id-{name}"),
        name: name.to_string(),
        dimension: "minecraft:overworld".to_string(),
        x: 10.5,
        y: 64.0,
        z: -20.25,
        yaw: Some(90.0),
    }
}

async fn connect(running: &RunningBridge) -> Client {
    let (socket, _) = connect_async(url(running)).await.expect("conectar WebSocket");
    socket
}

async fn send(socket: &mut Client, text: String) {
    socket
        .send(Message::Text(text.into()))
        .await
        .expect("enviar frame");
}

/// Lê o próximo frame de texto e o decodifica; um Close vira `Err(código)`.
async fn recv(socket: &mut Client) -> Result<Envelope<ServerMessage>, u16> {
    loop {
        let next = timeout(Duration::from_secs(3), socket.next())
            .await
            .expect("timeout aguardando frame");
        match next {
            Some(Ok(Message::Text(text))) => {
                return Ok(serde_json::from_str(text.as_str()).expect("envelope JSON válido"));
            }
            Some(Ok(Message::Close(Some(frame)))) => return Err(u16::from(frame.code)),
            Some(Ok(Message::Close(None))) => return Err(0),
            Some(Ok(_)) => continue,
            other => panic!("conexão terminou sem Close: {other:?}"),
        }
    }
}

/// Autentica e consome world_info + player_snapshot iniciais.
async fn authenticate(socket: &mut Client, since: Option<i64>) {
    send(socket, hello(TOKEN, 1, since)).await;
    match recv(socket).await.expect("world_info") {
        Envelope {
            version,
            payload: ServerMessage::WorldInfo { server_name, seed, default_dimension, bedrock_version },
            ..
        } => {
            assert_eq!(version, 1);
            assert_eq!(server_name, "Teste");
            assert_eq!(seed, SEED);
            assert_eq!(default_dimension, "minecraft:overworld");
            assert_eq!(bedrock_version, "1.26.70");
        }
        other => panic!("esperava world_info, veio {other:?}"),
    }
    match recv(socket).await.expect("player_snapshot") {
        Envelope {
            payload: ServerMessage::PlayerSnapshot { .. },
            ..
        } => {}
        other => panic!("esperava player_snapshot, veio {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rejects_wrong_token_wrong_version_and_missing_hello_with_1008() {
    let (running, _handle) = start_bridge(test_config());

    for payload in [
        hello("bm_secret_token_999999", 1, None),
        hello(TOKEN, 2, None),
        request_snapshot(),
        "{".to_string(),
    ] {
        let mut socket = connect(&running).await;
        send(&mut socket, payload.clone()).await;
        let code = loop {
            match recv(&mut socket).await {
                Err(code) => break code,
                Ok(message) => panic!("não deveria receber dados antes de autenticar: {message:?}"),
            }
        };
        assert_eq!(code, 1008, "payload {payload}");
    }

    running.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delivers_world_info_snapshot_history_live_and_resumes_from_cursor() {
    let (running, handle) = start_bridge(test_config());
    let first_pos = BlockPos::new(10, 64, -20);
    handle.delta(BlockDelta::new(
        "minecraft:overworld",
        first_pos,
        "minecraft:stone_bricks",
    ));
    handle.players(vec![player("Steve")]);
    tokio::time::sleep(Duration::from_millis(80)).await;

    // Cliente A: primeira conexão, sem cursor -> recebe histórico retido.
    let mut a = connect(&running).await;
    authenticate(&mut a, None).await;
    let first_ts = match recv(&mut a).await.expect("delta inicial") {
        Envelope {
            payload: ServerMessage::DeltaBatch { deltas },
            ..
        } => {
            assert_eq!(deltas.len(), 1);
            assert_eq!(deltas[0].dimension, "minecraft:overworld");
            assert_eq!(deltas[0].pos, first_pos);
            assert_eq!(deltas[0].block_id, "minecraft:stone_bricks");
            assert!(deltas[0].updated_at_ms > 0);
            deltas[0].updated_at_ms
        }
        other => panic!("esperava delta_batch, veio {other:?}"),
    };

    // Snapshot de jogadores chega ao vivo quando o adaptador publica.
    let updated = vec![player("Steve"), player("Alex")];
    handle.players(updated.clone());
    match recv(&mut a).await.expect("snapshot atualizado") {
        Envelope {
            payload: ServerMessage::PlayerSnapshot { players },
            ..
        } => assert_eq!(players, updated),
        other => panic!("esperava player_snapshot, veio {other:?}"),
    }

    // Delta ao vivo chega após o flush.
    handle.delta(BlockDelta::new(
        "minecraft:nether",
        BlockPos::new(11, 64, -20),
        "minecraft:dirt",
    ));
    let second_ts = match recv(&mut a).await.expect("delta ao vivo") {
        Envelope {
            payload: ServerMessage::DeltaBatch { deltas },
            ..
        } => {
            assert_eq!(deltas.len(), 1);
            assert_eq!(deltas[0].dimension, "minecraft:nether");
            assert!(deltas[0].updated_at_ms > first_ts);
            deltas[0].updated_at_ms
        }
        other => panic!("esperava delta_batch, veio {other:?}"),
    };

    // hello repetido com token válido é idempotente; request_snapshot reenvia os metadados.
    send(&mut a, hello(TOKEN, 1, None)).await;
    send(&mut a, request_snapshot()).await;
    match recv(&mut a).await.expect("world_info reenviado") {
        Envelope {
            payload: ServerMessage::WorldInfo { .. },
            ..
        } => {}
        other => panic!("esperava world_info, veio {other:?}"),
    }
    match recv(&mut a).await.expect("player_snapshot reenviado") {
        Envelope {
            payload: ServerMessage::PlayerSnapshot { players },
            ..
        } => assert_eq!(players, updated),
        other => panic!("esperava player_snapshot, veio {other:?}"),
    }

    // Cliente B: reconecta com cursor e recebe apenas deltas mais novos.
    let mut b = connect(&running).await;
    authenticate(&mut b, Some(first_ts)).await;
    match recv(&mut b).await.expect("histórico filtrado pelo cursor") {
        Envelope {
            payload: ServerMessage::DeltaBatch { deltas },
            ..
        } => {
            assert_eq!(deltas.len(), 1);
            assert_eq!(deltas[0].updated_at_ms, second_ts);
            assert_eq!(deltas[0].pos, BlockPos::new(11, 64, -20));
        }
        other => panic!("esperava delta_batch, veio {other:?}"),
    }

    running.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn history_is_limited_and_timestamps_are_strictly_increasing() {
    let mut config = test_config();
    config.max_history = 2;
    let (running, handle) = start_bridge(config);

    for index in 0..3 {
        handle.delta(BlockDelta::new(
            "minecraft:overworld",
            BlockPos::new(index, 64, 0),
            "minecraft:stone",
        ));
    }
    tokio::time::sleep(Duration::from_millis(80)).await;

    let mut socket = connect(&running).await;
    authenticate(&mut socket, None).await;
    let mut deltas = Vec::new();
    while deltas.len() < 2 {
        match recv(&mut socket).await.expect("delta retido") {
            Envelope {
                payload: ServerMessage::DeltaBatch { deltas: batch },
                ..
            } => deltas.extend(batch),
            other => panic!("esperava delta_batch, veio {other:?}"),
        }
    }
    assert_eq!(deltas.len(), 2, "histórico limitado a max_history=2");
    assert_eq!(deltas[0].pos, BlockPos::new(1, 64, 0));
    assert_eq!(deltas[1].pos, BlockPos::new(2, 64, 0));
    assert!(deltas[0].updated_at_ms < deltas[1].updated_at_ms);

    // O timestamp do segundo delta também precisa ser maior que o do delta descartado.
    handle.delta(BlockDelta::new(
        "minecraft:overworld",
        BlockPos::new(3, 64, 0),
        "minecraft:stone",
    ));
    let third_ts = match recv(&mut socket).await.expect("delta live") {
        Envelope {
            payload: ServerMessage::DeltaBatch { deltas },
            ..
        } => deltas[0].updated_at_ms,
        other => panic!("esperava delta_batch, veio {other:?}"),
    };
    assert!(third_ts > deltas[1].updated_at_ms);

    running.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_closes_authenticated_clients_with_1001() {
    let (running, _handle) = start_bridge(test_config());
    let mut socket = connect(&running).await;
    authenticate(&mut socket, None).await;

    running.stop();
    let code = loop {
        match recv(&mut socket).await {
            Err(code) => break code,
            Ok(_) => continue,
        }
    };
    assert_eq!(code, 1001);
    running.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enforces_max_connections_and_frees_slots_on_disconnect() {
    let mut config = test_config();
    config.max_connections = 1;
    let (running, _handle) = start_bridge(config);

    let mut first = connect(&running).await;
    authenticate(&mut first, None).await;

    let mut busy = connect(&running).await;
    let code = loop {
        match recv(&mut busy).await {
            Err(code) => break code,
            Ok(_) => continue,
        }
    };
    assert_eq!(code, 1013, "segunda conexão deve ser recusada com TryAgainLater");

    // Fecha a primeira conexão e aguarda o semáforo ser liberado.
    first.close(None).await.ok();
    drop(first);
    let mut authenticated = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(30)).await;
        let mut next = connect(&running).await;
        send(&mut next, hello(TOKEN, 1, None)).await;
        match recv(&mut next).await {
            Ok(Envelope {
                payload: ServerMessage::WorldInfo { .. },
                ..
            }) => {
                authenticated = true;
                break;
            }
            _ => continue,
        }
    }
    assert!(authenticated, "vaga deveria ser liberada após a desconexão");

    running.shutdown().await;
}
