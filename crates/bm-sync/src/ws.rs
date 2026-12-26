//! Transporte WebSocket/WSS real atrás de [`SyncTransport`].
//!
//! Roda um runtime tokio `current_thread` em thread própria; a thread de UI só toca
//! canais em memória. TLS usa `rustls` (sem OpenSSL). Habilitado pela feature `ws`.
//!
//! A thread interna reconecta sozinha com backoff exponencial (1 s até 30 s): cada
//! queda ou recusa vira um [`SyncError::Transport`] no próximo `poll_raw`, e as
//! mensagens enviadas enquanto o socket está fora ficam na fila até a conexão voltar.

use crate::{SyncError, SyncTransport, DEFAULT_RECONNECT_INITIAL_MS, DEFAULT_RECONNECT_MAX_MS};
use futures_util::future::{select, Either};
use futures_util::{SinkExt, StreamExt};
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc::{self as tokio_mpsc, UnboundedSender};
use tokio_tungstenite::tungstenite::Message;

/// Teto para o fechamento limpo do socket durante o `drop`.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

enum Incoming {
    Text(String),
    Error(String),
}

enum SessionEnd {
    /// A conexão caiu ou falhou; a thread deve aguardar o backoff e reconectar.
    Failed,
    /// O transporte foi descartado; a thread deve terminar.
    Shutdown,
}

/// Transporte WebSocket/WSS para o relay ou endpoint LAN.
///
/// `connect` retorna imediatamente; a conexão acontece na thread interna. Mensagens
/// enviadas antes de o handshake terminar, ou durante uma queda, ficam no canal e
/// saem assim que o socket abrir. Erros de conexão, queda ou fechamento chegam pelo
/// próximo `poll_raw` e a thread tenta reconectar sozinha com backoff exponencial.
pub struct WebSocketTransport {
    outgoing: Option<UnboundedSender<String>>,
    incoming: Receiver<Incoming>,
    thread: Option<JoinHandle<()>>,
    closed: bool,
}

impl WebSocketTransport {
    /// Inicia a conexão com `url` (`ws://` ou `wss://`) numa thread própria.
    pub fn connect(url: impl Into<String>) -> Result<Self, SyncError> {
        Self::connect_with_backoff(
            url,
            backoff_ms(DEFAULT_RECONNECT_INITIAL_MS),
            backoff_ms(DEFAULT_RECONNECT_MAX_MS),
        )
    }

    fn connect_with_backoff(
        url: impl Into<String>,
        initial_backoff_ms: u64,
        max_backoff_ms: u64,
    ) -> Result<Self, SyncError> {
        let url = url.into();
        if !(url.starts_with("ws://") || url.starts_with("wss://")) {
            return Err(SyncError::Transport(
                "URL de WebSocket precisa começar por ws:// ou wss://".to_string(),
            ));
        }
        let initial_backoff_ms = initial_backoff_ms.max(1);
        let max_backoff_ms = max_backoff_ms.max(initial_backoff_ms);
        let (out_tx, out_rx) = tokio_mpsc::unbounded_channel::<String>();
        let (in_tx, in_rx) = mpsc::channel::<Incoming>();
        let thread = std::thread::Builder::new()
            .name("bm-sync-ws".to_string())
            .spawn(move || run(&url, out_rx, in_tx, initial_backoff_ms, max_backoff_ms))
            .map_err(|err| SyncError::Transport(format!("falha ao criar thread: {err}")))?;
        Ok(Self {
            outgoing: Some(out_tx),
            incoming: in_rx,
            thread: Some(thread),
            closed: false,
        })
    }

    /// Encerra o envio, fecha o socket e espera a thread terminar.
    pub fn shutdown(mut self) {
        self.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    fn close(&mut self) {
        self.closed = true;
        self.outgoing.take();
    }
}

impl Drop for WebSocketTransport {
    fn drop(&mut self) {
        // Só sinaliza o fim; não bloqueia a thread de UI esperando o fechamento do socket.
        self.close();
    }
}

impl SyncTransport for WebSocketTransport {
    fn poll_raw(&mut self) -> Result<Option<String>, SyncError> {
        match self.incoming.try_recv() {
            Ok(Incoming::Text(text)) => Ok(Some(text)),
            Ok(Incoming::Error(message)) => Err(SyncError::Transport(message)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                if self.closed {
                    Ok(None)
                } else {
                    self.closed = true;
                    Err(SyncError::Transport(
                        "thread do WebSocket terminou inesperadamente".to_string(),
                    ))
                }
            }
        }
    }

    fn send_raw(&mut self, raw: &str) -> Result<(), SyncError> {
        if self.closed {
            return Err(SyncError::Transport("WebSocket fechado".to_string()));
        }
        match &self.outgoing {
            Some(sender) => sender
                .send(raw.to_string())
                .map_err(|_| SyncError::Transport("WebSocket fechado".to_string())),
            None => Err(SyncError::Transport("WebSocket fechado".to_string())),
        }
    }
}

fn backoff_ms(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(1_000).max(1)
}

/// Laço da thread interna: conecta, opera a sessão e reconecta com backoff.
fn run(
    url: &str,
    mut outgoing: tokio_mpsc::UnboundedReceiver<String>,
    incoming: mpsc::Sender<Incoming>,
    initial_backoff_ms: u64,
    max_backoff_ms: u64,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            let _ = incoming.send(Incoming::Error(format!(
                "falha ao criar runtime tokio: {err}"
            )));
            return;
        }
    };
    runtime.block_on(async move {
        let mut backoff = initial_backoff_ms;
        let mut pending: VecDeque<String> = VecDeque::new();
        loop {
            match tokio_tungstenite::connect_async(url).await {
                Ok((stream, _response)) => {
                    backoff = initial_backoff_ms;
                    match run_session(stream, &mut outgoing, &mut pending, &incoming).await {
                        SessionEnd::Shutdown => return,
                        SessionEnd::Failed => {}
                    }
                }
                Err(err) => {
                    if incoming
                        .send(Incoming::Error(format!("falha ao conectar: {err}")))
                        .is_err()
                    {
                        return;
                    }
                }
            }

            // Espera o backoff sem descartar mensagens novas nem ignorar o shutdown.
            let mut sleep = std::pin::pin!(tokio::time::sleep(Duration::from_millis(backoff)));
            loop {
                let next_outgoing = Box::pin(outgoing.recv());
                match select(sleep.as_mut(), next_outgoing).await {
                    Either::Left((_, _)) => break,
                    Either::Right((Some(text), _)) => pending.push_back(text),
                    Either::Right((None, _)) => return,
                }
            }
            backoff = backoff.saturating_mul(2).min(max_backoff_ms);
        }
    });
}

/// Opera uma conexão aberta até cair ou até o transporte ser descartado.
async fn run_session<S>(
    stream: tokio_tungstenite::WebSocketStream<S>,
    outgoing: &mut tokio_mpsc::UnboundedReceiver<String>,
    pending: &mut VecDeque<String>,
    incoming: &mpsc::Sender<Incoming>,
) -> SessionEnd
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut sink, mut source) = stream.split();

    while let Some(text) = pending.pop_front() {
        if let Err(err) = sink.send(Message::Text(text.clone().into())).await {
            pending.push_front(text);
            let _ = incoming.send(Incoming::Error(format!("falha ao enviar: {err}")));
            return SessionEnd::Failed;
        }
    }

    loop {
        // `recv` e `next` são cancel-safe: descartar o ramo que não completou
        // não perde mensagem alguma.
        let next_outgoing = Box::pin(outgoing.recv());
        let next_incoming = Box::pin(source.next());
        match select(next_outgoing, next_incoming).await {
            Either::Left((Some(text), _)) => {
                if let Err(err) = sink.send(Message::Text(text.into())).await {
                    let _ = incoming.send(Incoming::Error(format!("falha ao enviar: {err}")));
                    return SessionEnd::Failed;
                }
            }
            Either::Left((None, _)) => {
                let _ = tokio::time::timeout(CLOSE_TIMEOUT, sink.close()).await;
                return SessionEnd::Shutdown;
            }
            Either::Right((incoming_message, _)) => match incoming_message {
                Some(Ok(Message::Text(text))) => {
                    if incoming.send(Incoming::Text(text.to_string())).is_err() {
                        return SessionEnd::Shutdown;
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    if let Err(err) = sink.send(Message::Pong(payload)).await {
                        let _ = incoming.send(Incoming::Error(format!("falha no ping: {err}")));
                        return SessionEnd::Failed;
                    }
                }
                Some(Ok(Message::Close(_))) | None => {
                    let message = "conexão encerrada pelo servidor".to_string();
                    let _ = incoming.send(Incoming::Error(message));
                    return SessionEnd::Failed;
                }
                Some(Ok(_)) => {}
                Some(Err(err)) => {
                    let _ = incoming.send(Incoming::Error(format!("erro de WebSocket: {err}")));
                    return SessionEnd::Failed;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionState, SyncConfig, SyncState};
    use bm_core::{Dimension, Seed};
    use bm_protocol::{AuthToken, ClientMessage, Envelope, ServerMessage};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    fn poll_until<F>(transport: &mut WebSocketTransport, mut done: F) -> Result<String, SyncError>
    where
        F: FnMut(&Result<Option<String>, SyncError>) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let result = transport.poll_raw();
            if done(&result) {
                return result.map(|text| text.unwrap_or_default());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("tempo esgotado aguardando o transporte");
    }

    /// Sobe um servidor WebSocket local que ecoa texto, fecha ao receber "bye" e
    /// aceita várias conexões seguidas (para testar reconexão).
    fn spawn_echo_server() -> (std::net::SocketAddr, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let accepted = Arc::clone(&connections);
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        return;
                    };
                    accepted.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                            return;
                        };
                        while let Some(message) = socket.next().await {
                            match message {
                                Ok(Message::Text(text)) => {
                                    if text.as_str() == "bye" {
                                        let _ = socket.send(Message::Close(None)).await;
                                        break;
                                    }
                                    if socket.send(Message::Text(text)).await.is_err() {
                                        break;
                                    }
                                }
                                Ok(Message::Close(_)) | Err(_) => break,
                                Ok(_) => {}
                            }
                        }
                    });
                }
            });
        });
        (addr, connections)
    }

    #[test]
    fn rejects_invalid_url_scheme() {
        assert!(WebSocketTransport::connect("http://127.0.0.1:1").is_err());
    }

    #[test]
    fn round_trips_hello_and_reconnects_after_server_close() {
        let (addr, connections) = spawn_echo_server();
        let mut transport =
            WebSocketTransport::connect_with_backoff(format!("ws://{addr}/"), 20, 80).unwrap();
        let token = AuthToken::parse("bm_secret_token_123456").unwrap();
        let hello = Envelope::new(
            1_700_000_000_000,
            ClientMessage::Hello {
                token,
                since_timestamp_ms: None,
            },
        );
        let raw = bm_protocol::encode_client_message(&hello).unwrap();
        transport.send_raw(&raw).unwrap();

        let echoed = poll_until(&mut transport, |result| matches!(result, Ok(Some(_)))).unwrap();
        assert_eq!(echoed, raw);
        assert!(!echoed.contains("REDACTED"));

        transport.send_raw("bye").unwrap();
        let closed = poll_until(&mut transport, |result| result.is_err()).unwrap_err();
        match closed {
            SyncError::Transport(message) => {
                assert!(message.contains("encerrada pelo servidor"), "{message}");
            }
            other => panic!("esperado erro de transporte, veio {other:?}"),
        }

        // A thread reconecta sozinha e a mensagem enviada durante a queda é entregue.
        transport.send_raw("depois do fechamento").unwrap();
        let echoed_after = poll_until(
            &mut transport,
            |result| matches!(result, Ok(Some(text)) if text == "depois do fechamento"),
        )
        .unwrap();
        assert_eq!(echoed_after, "depois do fechamento");
        assert!(connections.load(Ordering::SeqCst) >= 2);
        transport.shutdown();
    }

    #[test]
    fn connection_refused_is_reported_and_retried() {
        // Reserva uma porta livre e fecha em seguida para forçar recusa.
        let addr = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap()
        };
        let mut transport =
            WebSocketTransport::connect_with_backoff(format!("ws://{addr}/"), 20, 80).unwrap();
        let first = poll_until(&mut transport, |result| result.is_err()).unwrap_err();
        match first {
            SyncError::Transport(message) => {
                assert!(message.contains("falha ao conectar"), "{message}");
            }
            other => panic!("esperado erro de transporte, veio {other:?}"),
        }

        // Não desiste após a primeira recusa: uma nova tentativa gera novo erro.
        let second = poll_until(&mut transport, |result| result.is_err()).unwrap_err();
        assert!(matches!(second, SyncError::Transport(_)));
        assert!(!transport.closed);
        transport.shutdown();
    }

    #[test]
    fn messages_sent_during_backoff_are_preserved_in_order() {
        let (addr, _connections) = spawn_echo_server();
        let mut transport =
            WebSocketTransport::connect_with_backoff(format!("ws://{addr}/"), 20, 80).unwrap();
        transport.send_raw("primeira").unwrap();
        transport.send_raw("segunda").unwrap();
        transport.send_raw("terceira").unwrap();

        let mut received = Vec::new();
        while received.len() < 3 {
            let text = poll_until(&mut transport, |result| matches!(result, Ok(Some(_)))).unwrap();
            received.push(text);
        }
        assert_eq!(received, vec!["primeira", "segunda", "terceira"]);
        transport.shutdown();
    }

    #[test]
    fn connecting_websocket_sends_one_hello_while_server_is_silent() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let hello_count = Arc::new(AtomicUsize::new(0));
        let server_count = Arc::clone(&hello_count);
        let server = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
                while tokio::time::Instant::now() < deadline {
                    match tokio::time::timeout_at(deadline, socket.next()).await {
                        Ok(Some(Ok(Message::Text(text)))) => {
                            if serde_json::from_str::<Envelope<ClientMessage>>(text.as_str())
                                .is_ok_and(|envelope| {
                                    matches!(envelope.payload, ClientMessage::Hello { .. })
                                })
                            {
                                server_count.fetch_add(1, Ordering::SeqCst);
                            }
                        }
                        Ok(Some(Ok(_))) => {}
                        Ok(Some(Err(_))) | Ok(None) | Err(_) => break,
                    }
                }
                let response = Envelope::new(
                    500,
                    ServerMessage::WorldInfo {
                        server_name: "Servidor de teste".to_string(),
                        seed: Seed(5),
                        default_dimension: Dimension::Overworld,
                        bedrock_version: "1.26.70".to_string(),
                    },
                );
                let _ = socket
                    .send(Message::Text(
                        serde_json::to_string(&response).unwrap().into(),
                    ))
                    .await;
                tokio::time::sleep(Duration::from_millis(250)).await;
            });
        });

        let mut transport = WebSocketTransport::connect(format!("ws://{addr}/")).unwrap();
        let config = SyncConfig::new(
            bm_storage::ConnectionMode::Relay,
            format!("ws://{addr}/"),
            AuthToken::parse("bm_secret_token_123456").unwrap(),
        );
        let mut state = SyncState::default();
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(500) {
            state
                .tick(
                    &mut transport,
                    &config,
                    started.elapsed().as_millis() as i64,
                )
                .unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        let response_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < response_deadline && state.connection != ConnectionState::Connected {
            state.poll_all(&mut transport, &config, 1_000).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        server.join().unwrap();

        assert_eq!(hello_count.load(Ordering::SeqCst), 1);
        assert_eq!(state.connection, ConnectionState::Connected);
        transport.shutdown();
    }
}
