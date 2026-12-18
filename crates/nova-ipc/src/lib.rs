//! Comunicación entre NOVA Agent y sus clientes (UI, Switcher, devbridge).
//!
//! Transporte: socket local (`interprocess`): *named pipe* en Windows, socket Unix en otros
//! sistemas. Formato: un objeto JSON por línea.
//!
//! ```text
//! cliente → {"type":"request","id":1,"request":{"method":"library_list","params":{...}}}
//! agente  → {"type":"response","id":1,"ok":{...}}            | {"type":"response","id":1,"error":{...}}
//! cliente → {"type":"subscribe"}
//! agente  → {"type":"event","event":{"kind":"library_changed"}}
//! ```

pub mod agent_process;
#[cfg(windows)]
mod pipe_security;
pub mod protocol;
pub mod transport;

pub use agent_process::AgentSupervisor;
pub use protocol::*;
pub use transport::{bind, IpcClient, IpcError, ServerConn};
