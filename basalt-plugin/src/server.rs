//! Servidor WebSocket do plugin: accept loop com semáforo de conexões, handshake
//! autenticado por token e fan-out dos frames do hub.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{debug, info, warn};

use crate::config::{MAX_FRAME_BYTES, PROTOCOL_VERSION};
use crate::hub::HubShared;
use crate::wire::{ClientMessage, Envelope};

/// Tempo máximo entre abrir o WebSocket e enviar o `hello` válido.
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);

const CLOSE_POLICY_VIOLATION: u16 = 1008;
const CLOSE_GOING_AWAY: u16 = 1001;
const CLOSE_TRY_AGAIN_LATER: u16 = 1013;

type Sink = SplitSink<WebSocketStream<TcpStream>, Message>;

/// Aceita conexões até o sinal de stop, respeitando `max_connections`.
pub(crate) async fn accept_loop(
    listener: TcpListener,
    shared: Arc<HubShared>,
    stop_rx: watch::Receiver<bool>,
) {
    let semaphore = Arc::new(Semaphore::new(shared.max_connections()));
    let mut stop = stop_rx.clone();
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => break,
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(pair) => pair,
                    Err(error) => {
                        warn!(%error, "basalt-map-net: falha ao aceitar conexão");
                        continue;
                    }
                };
                let permit = match Arc::clone(&semaphore).try_acquire_owned() {
                    Ok(permit) => permit,
                    Err(_) => {
                        tokio::spawn(reject_busy(stream, peer));
                        continue;
                    }
                };
                let shared = Arc::clone(&shared);
                let stop = stop_rx.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(error) = serve_connection(stream, peer, shared, stop).await {
                        debug!(%peer, %error, "basalt-map-net: conexão encerrada");
                    }
                });
            }
        }
    }
    shared.close_all();
}

/// Recusa uma conexão quando o limite de conexões simultâneas foi atingido.
async fn reject_busy(stream: TcpStream, peer: SocketAddr) {
    let config = ws_config();
    let Ok(mut socket) = tokio_tungstenite::accept_async_with_config(stream, Some(config)).await
    else {
        return;
    };
    debug!(%peer, "basalt-map-net: limite de conexões atingido");
    let _ = close_with(&mut socket, CLOSE_TRY_AGAIN_LATER, "limite de conexoes atingido").await;
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES))
}

/// Envia um frame de Close e aguarda o flush do sink.
async fn close_with<S>(sink: &mut S, code: u16, reason: &str) -> Result<(), String>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let frame = CloseFrame {
        code: CloseCode::from(code),
        reason: reason.to_string().into(),
    };
    match tokio::time::timeout(Duration::from_secs(2), sink.send(Message::Close(Some(frame)))).await
    {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("timeout ao enviar close".to_string()),
    }
}

/// Motivo de recusa do handshake; o texto vai no Close 1008 e nunca contém o token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rejection {
    MissingHello,
    InvalidToken,
    UnsupportedVersion,
    Malformed,
    FrameTooLarge,
}

impl Rejection {
    fn reason(self) -> &'static str {
        match self {
            Self::MissingHello => "hello obrigatório como primeira mensagem",
            Self::InvalidToken => "token inválido",
            Self::UnsupportedVersion => "versão de protocolo não suportada",
            Self::Malformed => "mensagem inválida",
            Self::FrameTooLarge => "quadro grande demais",
        }
    }
}

/// Valida o primeiro frame: precisa ser um `hello` v1 com token correto.
fn authenticate(frame: &str, shared: &HubShared) -> Result<Option<i64>, Rejection> {
    if frame.len() > MAX_FRAME_BYTES {
        return Err(Rejection::FrameTooLarge);
    }
    let envelope: Envelope<ClientMessage> =
        serde_json::from_str(frame).map_err(|_| Rejection::Malformed)?;
    if envelope.version != PROTOCOL_VERSION {
        return Err(Rejection::UnsupportedVersion);
    }
    match envelope.payload {
        ClientMessage::Hello {
            token,
            since_timestamp_ms,
        } => {
            if shared.token_matches(&token) {
                Ok(since_timestamp_ms)
            } else {
                Err(Rejection::InvalidToken)
            }
        }
        ClientMessage::RequestSnapshot => Err(Rejection::MissingHello),
    }
}

async fn serve_connection(
    stream: TcpStream,
    _peer: SocketAddr,
    shared: Arc<HubShared>,
    mut stop_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let mut socket =
        tokio_tungstenite::accept_async_with_config(stream, Some(ws_config()))
            .await
            .map_err(|error| format!("handshake WebSocket falhou: {error}"))?;

    // --- Handshake: aguarda o hello dentro de AUTH_TIMEOUT ---
    let first = tokio::time::timeout(AUTH_TIMEOUT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => return Ok(text.as_str().to_string()),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Close(_))) | None => return Err("fechado pelo cliente".to_string()),
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(format!("erro ao ler hello: {error}")),
            }
        }
    })
    .await;

    let frame = match first {
        Ok(Ok(frame)) => frame,
        Ok(Err(error)) => return Err(error),
        Err(_) => {
            let _ = close_with(&mut socket, CLOSE_POLICY_VIOLATION, "timeout aguardando hello").await;
            return Ok(());
        }
    };

    let since = match authenticate(&frame, &shared) {
        Ok(since) => since,
        Err(rejection) => {
            debug!(?rejection, "basalt-map-net: handshake recusado");
            let _ = close_with(&mut socket, CLOSE_POLICY_VIOLATION, rejection.reason()).await;
            return Ok(());
        }
    };

    // Assina antes de qualquer await de escrita: deltas ao vivo ficam no canal e chegam
    // depois dos frames iniciais, que já saem na ordem correta.
    let (subscriber_id, mut rx, initial_frames) = shared.subscribe(since);
    let (mut sink, mut source) = socket.split();

    for frame in initial_frames {
        if send_text(&mut sink, frame).await.is_err() {
            shared.unsubscribe(subscriber_id);
            return Ok(());
        }
    }
    info!("basalt-map-net: cliente autenticado");

    let mut close_reason: Option<(&'static str, u16, &'static str)> = None;
    loop {
        tokio::select! {
            biased;
            _ = stop_rx.changed() => {
                close_reason = Some(("shutdown", CLOSE_GOING_AWAY, "servidor encerrando"));
                break;
            }
            outgoing = rx.recv() => match outgoing {
                Some(frame) => {
                    if send_text(&mut sink, frame).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
            incoming = source.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    match handle_client_text(text.as_str(), &shared) {
                        ClientAction::Ignore => {}
                        ClientAction::Send(frames) => {
                            let mut failed = false;
                            for frame in frames {
                                if send_text(&mut sink, frame).await.is_err() {
                                    failed = true;
                                    break;
                                }
                            }
                            if failed {
                                break;
                            }
                        }
                        ClientAction::Close(reason) => {
                            close_reason = Some(("rejeitado", CLOSE_POLICY_VIOLATION, reason));
                            break;
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    if sink.send(Message::Pong(payload)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    debug!(%error, "basalt-map-net: erro de leitura");
                    break;
                }
            },
        }
    }

    if let Some((_, code, reason)) = close_reason {
        let _ = close_with(&mut sink, code, reason).await;
    }
    shared.unsubscribe(subscriber_id);
    Ok(())
}

async fn send_text(sink: &mut Sink, frame: String) -> Result<(), ()> {
    sink.send(Message::Text(frame.into()))
        .await
        .map_err(|_| ())
}

enum ClientAction {
    Ignore,
    Send(Vec<String>),
    Close(&'static str),
}

/// Processa uma mensagem recebida depois de autenticado.
fn handle_client_text(frame: &str, shared: &HubShared) -> ClientAction {
    if frame.len() > MAX_FRAME_BYTES {
        return ClientAction::Close(Rejection::FrameTooLarge.reason());
    }
    let envelope: Envelope<ClientMessage> = match serde_json::from_str(frame) {
        Ok(envelope) => envelope,
        Err(_) => return ClientAction::Close(Rejection::Malformed.reason()),
    };
    if envelope.version != PROTOCOL_VERSION {
        return ClientAction::Close(Rejection::UnsupportedVersion.reason());
    }
    match envelope.payload {
        // hello repetido com token válido é idempotente; com token errado, encerra.
        ClientMessage::Hello { token, .. } => {
            if shared.token_matches(&token) {
                ClientAction::Ignore
            } else {
                ClientAction::Close(Rejection::InvalidToken.reason())
            }
        }
        ClientMessage::RequestSnapshot => ClientAction::Send(shared.snapshot_frames()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{BridgeConfig, SecretToken};

    const TOKEN: &str = "bm_secret_token_123456";

    fn shared() -> HubShared {
        let config = BridgeConfig {
            token: SecretToken::parse(TOKEN).unwrap(),
            ..BridgeConfig::default()
        };
        HubShared::new(config)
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

    #[test]
    fn accepts_valid_hello_and_returns_cursor() {
        let shared = shared();
        assert_eq!(authenticate(&hello(TOKEN, 1, Some(42)), &shared), Ok(Some(42)));
        assert_eq!(authenticate(&hello(TOKEN, 1, None), &shared), Ok(None));
    }

    #[test]
    fn rejects_wrong_token_missing_hello_and_wrong_version() {
        let shared = shared();
        assert_eq!(
            authenticate(&hello("bm_secret_token_999999", 1, None), &shared),
            Err(Rejection::InvalidToken)
        );
        assert_eq!(
            authenticate(
                r#"{"version":1,"timestamp_ms":1,"payload":{"type":"request_snapshot"}}"#,
                &shared
            ),
            Err(Rejection::MissingHello)
        );
        assert_eq!(
            authenticate(&hello(TOKEN, 2, None), &shared),
            Err(Rejection::UnsupportedVersion)
        );
        assert_eq!(authenticate("{", &shared), Err(Rejection::Malformed));
    }

    #[test]
    fn post_auth_hello_is_idempotent_but_bad_token_closes() {
        let shared = shared();
        assert!(matches!(
            handle_client_text(&hello(TOKEN, 1, None), &shared),
            ClientAction::Ignore
        ));
        assert!(matches!(
            handle_client_text(&hello("bm_secret_token_999999", 1, None), &shared),
            ClientAction::Close(_)
        ));
        assert!(matches!(
            handle_client_text(
                r#"{"version":1,"timestamp_ms":1,"payload":{"type":"request_snapshot"}}"#,
                &shared
            ),
            ClientAction::Send(frames) if frames.len() == 2
        ));
    }
}
