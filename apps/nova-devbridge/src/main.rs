//! Puente de desarrollo: expone NOVA Agent por HTTP **solo en 127.0.0.1** para que la UI pueda
//! ejecutarse en un navegador (pruebas visuales automatizadas). No forma parte del producto.
//!
//! - `POST /rpc`             → petición del protocolo (`nova_ipc::Request`)
//! - `GET  /events`          → eventos del agente (Server-Sent Events)
//! - `GET  /art/{id}/{kind}` → imagen local de un juego

use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::sse::{Event as SseEvent, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::Stream;
use nova_core::library::ArtworkKind;
use nova_ipc::{AgentSupervisor, IpcClient, IpcError, Request};
use serde_json::{json, Value};
use tokio::sync::Mutex;

#[derive(Clone, Default)]
struct Bridge {
    client: Arc<Mutex<Option<Arc<IpcClient>>>>,
    /// Mismo arranque que la UI: si el agente no está, se inicia como proceso independiente.
    supervisor: Arc<AgentSupervisor>,
}

impl Bridge {
    async fn call(&self, req: Request) -> Result<Value, IpcError> {
        for _ in 0..2 {
            let client = {
                let mut g = self.client.lock().await;
                if g.is_none() {
                    *g = Some(Arc::new(self.supervisor.connect_or_spawn().await?));
                }
                Arc::clone(g.as_ref().expect("cliente"))
            };
            match client.call(req.clone()).await {
                Err(IpcError::Closed | IpcError::Unavailable(_)) => *self.client.lock().await = None,
                other => return other,
            }
        }
        Err(IpcError::Unavailable("se perdió la conexión con NOVA Agent".into()))
    }
}

async fn rpc(State(b): State<Bridge>, Json(req): Json<Request>) -> Response {
    let body = match b.call(req).await {
        Ok(v) => json!({ "ok": v }),
        Err(IpcError::Api(e)) => json!({ "error": e }),
        Err(e) => json!({ "error": { "code": "AGENT_UNAVAILABLE", "message": e.to_string() } }),
    };
    // charset explícito: algunos clientes (PowerShell 5.1) no asumen UTF-8 en JSON.
    ([(header::CONTENT_TYPE, "application/json; charset=utf-8")], body.to_string()).into_response()
}

async fn events(State(b): State<Bridge>) -> Response {
    // Garantiza que el agente exista antes de suscribirse; si no, el error llega a la UI.
    if let Err(e) = b.call(Request::AgentInfo).await {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": { "code": "AGENT_UNAVAILABLE", "message": e.to_string() } })))
            .into_response();
    }
    match IpcClient::subscribe(false).await {
        Ok(rx) => Sse::new(async_stream(Some(rx)))
            .keep_alive(axum::response::sse::KeepAlive::default())
            .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": { "code": "AGENT_UNAVAILABLE", "message": e.to_string() } })))
            .into_response(),
    }
}

/// Estado del puente y del agente (diagnóstico).
async fn health(State(b): State<Bridge>) -> Json<Value> {
    Json(match b.call(Request::AgentInfo).await {
        Ok(info) => json!({ "bridge": "ok", "agent": info }),
        Err(e) => json!({ "bridge": "ok", "agent": null, "error": e.to_string() }),
    })
}

fn async_stream(rx: Option<tokio::sync::mpsc::Receiver<nova_ipc::Event>>) -> impl Stream<Item = Result<SseEvent, Infallible>> {
    use futures::StreamExt;
    let s = match rx {
        Some(rx) => tokio_stream::wrappers::ReceiverStream::new(rx).boxed(),
        None => futures::stream::empty().boxed(),
    };
    s.map(|ev| Ok(SseEvent::default().data(serde_json::to_string(&ev).unwrap_or_default())))
}

async fn art(State(b): State<Bridge>, Path((id, kind)): Path<(String, String)>) -> Response {
    let Some(kind) = ArtworkKind::from_key(&kind.to_uppercase()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(Value::String(path)) = b.call(Request::ArtworkPath { id, kind }).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let ct = if path.to_lowercase().ends_with(".png") {
                "image/png"
            } else if path.to_lowercase().ends_with(".webp") {
                "image/webp"
            } else {
                "image/jpeg"
            };
            ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "max-age=3600")], Body::from(bytes)).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("NOVA_DEVBRIDGE_ADDR").unwrap_or_else(|_| "127.0.0.1:5174".into());
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("nova-devbridge: no se pudo abrir {addr}: {e}. ¿Hay otra instancia usando el puerto?");
            std::process::exit(1);
        }
    };
    let local = listener.local_addr().expect("dirección local");
    if !local.ip().is_loopback() {
        eprintln!("nova-devbridge: {local} no es loopback; el puente solo puede escuchar en 127.0.0.1.");
        std::process::exit(1);
    }
    eprintln!("nova-devbridge escuchando en http://{local}  (solo desarrollo)");

    let bridge = Bridge::default();
    match bridge.call(Request::AgentInfo).await {
        Ok(info) => eprintln!(
            "NOVA Agent conectado: PID {} · datos en {}",
            info["pid"],
            info["data_dir"].as_str().unwrap_or("?")
        ),
        Err(e) => eprintln!("AVISO: NOVA Agent no disponible todavía: {e}"),
    }

    let app = Router::new()
        .route("/rpc", post(rpc))
        .route("/events", get(events))
        .route("/health", get(health))
        .route("/art/{id}/{kind}", get(art))
        .with_state(bridge);
    axum::serve(listener, app).await.expect("servidor");
}
