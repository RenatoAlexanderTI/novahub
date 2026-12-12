use std::sync::atomic::{AtomicU64, Ordering};

use interprocess::local_socket::tokio::{prelude::*, Stream};
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, ToNsName};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf};

pub type RecvHalf = ReadHalf<Stream>;
pub type SendHalf = WriteHalf<Stream>;
use tokio::sync::{mpsc, Mutex};

use crate::protocol::{ApiError, ClientFrame, Event, Request, ServerFrame, SOCKET_NAME};

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("NOVA Agent no está disponible: {0}")]
    Unavailable(String),
    #[error("ya hay un NOVA Agent en ejecución")]
    AlreadyRunning,
    #[error("conexión cerrada por el agente")]
    Closed,
    #[error("mensaje inválido: {0}")]
    BadFrame(String),
    #[error("{}", .0.message)]
    Api(ApiError),
}

fn name() -> std::io::Result<interprocess::local_socket::Name<'static>> {
    SOCKET_NAME.to_ns_name::<GenericNamespaced>()
}

/// Crea el socket del agente. Falla con `AlreadyRunning` si otro agente lo tiene.
pub fn bind() -> Result<interprocess::local_socket::tokio::Listener, IpcError> {
    let n = name().map_err(|e| IpcError::Unavailable(e.to_string()))?;
    ListenerOptions::new().name(n).create_tokio().map_err(|e| {
        if e.kind() == std::io::ErrorKind::AddrInUse {
            IpcError::AlreadyRunning
        } else {
            IpcError::Unavailable(e.to_string())
        }
    })
}

/// Lado servidor de una conexión aceptada.
pub struct ServerConn {
    lines: Lines<BufReader<RecvHalf>>,
    send: SendHalf,
}

impl ServerConn {
    pub fn new(stream: Stream) -> Self {
        let (recv, send) = tokio::io::split(stream);
        Self { lines: BufReader::new(recv).lines(), send }
    }

    /// Lee el siguiente mensaje. `Ok(None)` = el cliente cerró.
    pub async fn next(&mut self) -> Result<Option<ClientFrame>, IpcError> {
        loop {
            match self.lines.next_line().await {
                Ok(Some(l)) if l.trim().is_empty() => continue,
                Ok(Some(l)) => {
                    return serde_json::from_str(&l).map(Some).map_err(|e| IpcError::BadFrame(e.to_string()))
                }
                Ok(None) => return Ok(None),
                Err(e) => return Err(IpcError::Unavailable(e.to_string())),
            }
        }
    }

    pub async fn send(&mut self, frame: &ServerFrame) -> Result<(), IpcError> {
        let mut s = serde_json::to_string(frame).map_err(|e| IpcError::BadFrame(e.to_string()))?;
        s.push('\n');
        self.send.write_all(s.as_bytes()).await.map_err(|_| IpcError::Closed)
    }

    /// Separa lectura y escritura (para conexiones de eventos que deben detectar el cierre).
    pub fn into_parts(self) -> (Lines<BufReader<RecvHalf>>, SendHalf) {
        (self.lines, self.send)
    }
}

/// Cliente de peticiones. Una petición en vuelo por conexión (se serializan con un mutex).
pub struct IpcClient {
    inner: Mutex<(Lines<BufReader<RecvHalf>>, SendHalf)>,
    next_id: AtomicU64,
}

impl IpcClient {
    pub async fn connect() -> Result<Self, IpcError> {
        let n = name().map_err(|e| IpcError::Unavailable(e.to_string()))?;
        let stream = Stream::connect(n).await.map_err(|e| IpcError::Unavailable(e.to_string()))?;
        let (recv, send) = tokio::io::split(stream);
        Ok(Self { inner: Mutex::new((BufReader::new(recv).lines(), send)), next_id: AtomicU64::new(1) })
    }

    pub async fn call(&self, request: Request) -> Result<serde_json::Value, IpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut line = serde_json::to_string(&ClientFrame::Request { id, request })
            .map_err(|e| IpcError::BadFrame(e.to_string()))?;
        line.push('\n');
        let mut guard = self.inner.lock().await;
        let (lines, send) = &mut *guard;
        send.write_all(line.as_bytes()).await.map_err(|_| IpcError::Closed)?;
        loop {
            let l = lines
                .next_line()
                .await
                .map_err(|e| IpcError::Unavailable(e.to_string()))?
                .ok_or(IpcError::Closed)?;
            match serde_json::from_str::<ServerFrame>(&l).map_err(|e| IpcError::BadFrame(e.to_string()))? {
                ServerFrame::Response { id: rid, ok, error } if rid == id => {
                    return match error {
                        Some(e) => Err(IpcError::Api(e)),
                        None => Ok(ok.unwrap_or(serde_json::Value::Null)),
                    };
                }
                _ => continue,
            }
        }
    }

    /// Abre una conexión dedicada a eventos. El canal se cierra si el agente se va.
    pub async fn subscribe(ui: bool) -> Result<mpsc::Receiver<Event>, IpcError> {
        let n = name().map_err(|e| IpcError::Unavailable(e.to_string()))?;
        let stream = Stream::connect(n).await.map_err(|e| IpcError::Unavailable(e.to_string()))?;
        let (recv, mut send) = tokio::io::split(stream);
        let mut frame = serde_json::to_string(&ClientFrame::Subscribe { ui }).expect("serializable");
        frame.push('\n');
        send.write_all(frame.as_bytes()).await.map_err(|_| IpcError::Closed)?;
        let (tx, rx) = mpsc::channel(64);
        tokio::spawn(async move {
            let _keep_send_open = send;
            let mut lines = BufReader::new(recv).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if let Ok(ServerFrame::Event { event }) = serde_json::from_str::<ServerFrame>(&l) {
                    if tx.send(event).await.is_err() {
                        break;
                    }
                }
            }
        });
        Ok(rx)
    }
}
