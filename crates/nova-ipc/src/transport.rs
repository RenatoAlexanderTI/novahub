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
    /// El agente en ejecución habla otra versión del protocolo (R4).
    #[error("NOVA Agent en ejecución usa el protocolo {agent} y esta interfaz el {client}")]
    ProtocolMismatch { agent: u32, client: u32 },
}

fn name() -> std::io::Result<interprocess::local_socket::Name<'static>> {
    SOCKET_NAME.to_ns_name::<GenericNamespaced>()
}

fn name_of(n: &str) -> std::io::Result<interprocess::local_socket::Name<'_>> {
    n.to_ns_name::<GenericNamespaced>()
}

/// Crea el socket del agente. Falla con `AlreadyRunning` si otro agente lo tiene.
///
/// En Windows el pipe se crea con una DACL explícita (ADR-0003, R3): solo el usuario que ejecuta
/// el agente y SYSTEM pueden abrirlo; los accesos por red se deniegan. Si no se puede construir
/// el descriptor, el agente **no** abre el canal (falla cerrado).
pub fn bind() -> Result<interprocess::local_socket::tokio::Listener, IpcError> {
    bind_at(SOCKET_NAME)
}

/// `bind` con otro nombre de canal (pruebas: no chocan con un agente en ejecución).
fn bind_at(socket: &str) -> Result<interprocess::local_socket::tokio::Listener, IpcError> {
    let n = name_of(socket).map_err(|e| IpcError::Unavailable(e.to_string()))?;
    let opts = ListenerOptions::new().name(n);
    #[cfg(windows)]
    let opts = {
        use interprocess::os::windows::local_socket::ListenerOptionsExt;
        let sd = crate::pipe_security::descriptor()
            .map_err(|e| IpcError::Unavailable(format!("no se pudo crear el descriptor de seguridad del canal: {e}")))?;
        opts.security_descriptor(sd)
    };
    opts.create_tokio().map_err(|e| {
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
    peer_pid: Option<u32>,
}

impl ServerConn {
    pub fn new(stream: Stream) -> Self {
        // PID del cliente según el sistema (no lo declara el cliente): Windows lo da el pipe
        // (`GetNamedPipeClientProcessId`) y Linux `SO_PEERCRED`.
        // `Pid` es `u32` en Windows e `i32` en Unix: la conversión solo es inútil en Windows.
        #[allow(clippy::useless_conversion)]
        let peer_pid = stream.peer_creds().ok().and_then(|c| c.pid()).and_then(|p| u32::try_from(p).ok());
        let (recv, send) = tokio::io::split(stream);
        Self { lines: BufReader::new(recv).lines(), send, peer_pid }
    }

    /// PID del proceso cliente, verificado por el sistema operativo.
    pub fn peer_pid(&self) -> Option<u32> {
        self.peer_pid
    }

    /// Lee el siguiente mensaje. `Ok(None)` = el cliente cerró.
    pub async fn next(&mut self) -> Result<Option<ClientFrame>, IpcError> {
        loop {
            match self.lines.next_line().await {
                Ok(Some(l)) if l.trim().is_empty() => continue,
                Ok(Some(l)) => return serde_json::from_str(&l).map(Some).map_err(|e| IpcError::BadFrame(e.to_string())),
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
        Self::connect_at(SOCKET_NAME).await
    }

    async fn connect_at(socket: &str) -> Result<Self, IpcError> {
        let n = name_of(socket).map_err(|e| IpcError::Unavailable(e.to_string()))?;
        let stream = Stream::connect(n).await.map_err(|e| IpcError::Unavailable(e.to_string()))?;
        let (recv, send) = tokio::io::split(stream);
        Ok(Self { inner: Mutex::new((BufReader::new(recv).lines(), send)), next_id: AtomicU64::new(1) })
    }

    /// R4: comprueba que el agente habla la misma versión del protocolo. Un agente residente de
    /// una versión anterior (p. ej. tras actualizar NOVA) se detecta aquí en lugar de fallar más
    /// tarde al interpretar un mensaje. Devuelve la respuesta de `agent_info`.
    pub async fn check_protocol(&self) -> Result<serde_json::Value, IpcError> {
        let info = self.call(Request::AgentInfo).await?;
        let agent = info.get("protocol").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;
        if agent != crate::protocol::PROTOCOL_VERSION {
            return Err(IpcError::ProtocolMismatch { agent, client: crate::protocol::PROTOCOL_VERSION });
        }
        Ok(info)
    }

    pub async fn call(&self, request: Request) -> Result<serde_json::Value, IpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut line = serde_json::to_string(&ClientFrame::Request { id, request }).map_err(|e| IpcError::BadFrame(e.to_string()))?;
        line.push('\n');
        let mut guard = self.inner.lock().await;
        let (lines, send) = &mut *guard;
        send.write_all(line.as_bytes()).await.map_err(|_| IpcError::Closed)?;
        loop {
            let l = lines.next_line().await.map_err(|e| IpcError::Unavailable(e.to_string()))?.ok_or(IpcError::Closed)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Ida y vuelta por el canal real (named pipe en Windows, socket local en Linux) con el mismo
    /// descriptor de seguridad que usa el agente: el propio usuario debe poder conectarse y el
    /// servidor debe ver el PID verdadero del cliente.
    #[tokio::test]
    async fn round_trip_over_the_real_channel_reports_the_peer_pid() {
        let socket = format!("nova-agent-test-{}", std::process::id());
        let listener = bind_at(&socket).expect("crear el canal con su descriptor de seguridad");
        let server = tokio::spawn(async move {
            let stream = listener.accept().await.expect("aceptar");
            let mut conn = ServerConn::new(stream);
            let peer = conn.peer_pid();
            let Some(ClientFrame::Request { id, .. }) = conn.next().await.expect("leer") else { panic!("se esperaba una petición") };
            conn.send(&ServerFrame::Response { id, ok: Some(json!({ "pong": true })), error: None }).await.expect("responder");
            peer
        });
        let client = IpcClient::connect_at(&socket).await.expect("el propio usuario puede conectarse");
        let r = client.call(Request::AgentInfo).await.expect("respuesta");
        assert_eq!(r["pong"], true);
        let peer = server.await.unwrap();
        assert_eq!(peer, Some(std::process::id()), "PID del cliente verificado por el sistema");
    }
}
