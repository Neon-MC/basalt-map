//! Transporte WebSocket/WSS real atrás de [`SyncTransport`].
//!
//! Roda um runtime tokio `current_thread` em thread própria; a thread de UI só toca
//! canais em memória. TLS usa `rustls` (sem OpenSSL). Habilitado pela feature `ws`.

use crate::{SyncError, SyncTransport};
use futures_util::future::{select, Either};
use futures_util::{SinkExt, StreamExt};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::mpsc::{self as tokio_mpsc, UnboundedSender};
use tokio_tungstenite::tungstenite::Message;

/// Teto para o fechamento limpo do socket durante o `drop`.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

enum Incoming {
    Text(String),
    Error(String),
}

/// Transporte WebSocket/WSS para o relay ou endpoint LAN.
///
/// `connect` retorna imediatamente; a conexão acontece na thread interna. Mensagens
/// enviadas antes de o handshake terminar ficam no canal e saem assim que abrir.
/// Erros de conexão, queda ou fechamento chegam pelo próximo `poll_raw`.
pub struct WebSocketTransport {
    outgoing: Option<UnboundedSender<String>>,
    incoming: Receiver<Incoming>,
    thread: Option<JoinHandle<()>>,
    closed: bool,
}

impl WebSocketTransport {
    /// Inicia a conexão com `url` (`ws://` ou `wss://`) numa thread própria.
    pub fn connect(url: impl Into<String>) -> Result<Self, SyncError> {
        let url = url.into();
        if !(url.starts_with("ws://") || url.starts_with("wss://")) {
            return Err(SyncError::Transport(
                "URL de WebSocket precisa começar com ws:// ou wss://".to_string(),
            ));
        }
        let (out_tx, out_rx) = tokio_mpsc::unbounded_channel::<String>();
        let (in_tx, in_rx) = mpsc::channel::<Incoming>();
        let thread = std::thread::Builder::new()
            .name("bm-sync-ws".to_string())
            .spawn(move || run(&url, out_rx, in_tx))
            .map_err(|err| SyncError::Transport(format!("falha ao criar thread: {err}")))?;
        Ok(Self {
            outgoing: Some(out_tx),
            incoming: in_rx,
            thread: Some(thread),
            closed: false,
        })
    }

    /// Encerra o envio e espera a thread terminar (com timeout de 1 s no fechamento).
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
        // Só sinaliza o fim; não bloqueia a thread de UI esperando o handshake de fechamento.
        self.close();
    }
}

impl SyncTransport for WebSocketTransport {
    fn poll_raw(&mut self) -> Result<Option<String>, SyncError> {
        match self.incoming.try_recv() {
            Ok(Incoming::Text(text)) => Ok(Some(text)),
            Ok(Incoming::Error(message)) => {
                self.closed = true;
                Err(SyncError::Transport(message))
            }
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

fn run(
    url: &str,
    mut outgoing: tokio_mpsc::UnboundedReceiver<String>,
    incoming: mpsc::Sender<Incoming>,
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
        let stream = match tokio_tungstenite::connect_async(url).await {
            Ok((stream, _response)) => stream,
            Err(err) => {
                let _ = incoming.send(Incoming::Error(format!("falha ao conectar: {err}")));
                return;
            }
        };
        let (mut sink, mut source) = stream.split();
        loop {
            // `recv` e `next` são cancel-safe: descartar o ramo que não completou
            // não perde mensagem alguma.
            let next_outgoing = Box::pin(outgoing.recv());
            let next_incoming = Box::pin(source.next());
            match select(next_outgoing, next_incoming).await {
                Either::Left((outgoing_message, _)) => match outgoing_message {
                    Some(text) => {
                        if let Err(err) = sink.send(Message::Text(text.into())).await {
                            let _ = incoming.send(Incoming::Error(format!(
                                "falha ao enviar: {err}"
                            )));
                            return;
                        }
                    }
                    None => {
                        let _ = tokio::time::timeout(CLOSE_TIMEOUT, sink.close()).await;
                        return;
                    }
                },
                Either::Right((incoming_message, _)) => match incoming_message {
                    Some(Ok(Message::Text(text))) => {
                        if incoming.send(Incoming::Text(text.to_string())).is_err() {
                            return;
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if let Err(err) = sink.send(Message::Pong(payload)).await {
                            let _ = incoming.send(Incoming::Error(format!(
                                "falha ao responder ping: {err}"
                            )));
                            return;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        let _ = incoming.send(Incoming::Error(
                            "conexão encerrada pelo servidor".to_string(),
                        ));
                        return;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        let _ = incoming.send(Incoming::Error(format!(
                            "erro de WebSocket: {err}"
                        )));
                        return;
                    }
                },
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_protocol::{AuthToken, ClientMessage, Envelope};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn poll_until<F>(transport: &mut WebSocketTransport, mut done: F) -> Option<String>
    where
        F: FnMut(&Result<Option<String>, SyncError>) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let result = transport.poll_raw();
            if done(&result) {
                return match result {
                    Ok(Some(text)) => Some(text),
                    _ => None,
                };
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    /// Sobe um servidor WebSocket local que ecoa texto e fecha ao receber "bye".
    fn spawn_echo_server() -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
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
        });
        addr
    }

    #[test]
    fn rejects_invalid_url_scheme() {
        assert!(WebSocketTransport::connect("http://127.0.0.1:1").is_err());
    }

    #[test]
    fn round_trips_hello_and_reports_server_close() {
        let addr = spawn_echo_server();
        let mut transport = WebSocketTransport::connect(format!("ws://{addr}/")).unwrap();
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
        let mut saw_error = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match transport.poll_raw() {
                Err(SyncError::Transport(message)) => {
                    assert!(message.contains("encerrada pelo servidor"));
                    saw_error = true;
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(saw_error);
        assert!(transport.send_raw("depois do fechamento").is_err());
        transport.shutdown();
    }

    #[test]
    fn connection_refused_is_reported_as_transport_error() {
        // Reserva uma porta livre e fecha em seguida para forçar recusa.
        let addr = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap()
        };
        let mut transport = WebSocketTransport::connect(format!("ws://{addr}/")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_error = false;
        while Instant::now() < deadline {
            match transport.poll_raw() {
                Err(SyncError::Transport(message)) => {
                    assert!(message.contains("falha ao conectar"));
                    saw_error = true;
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(saw_error);
        assert!(transport.closed);
    }
}
