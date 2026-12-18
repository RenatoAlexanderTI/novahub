//! Cliente mínimo del protocolo PINE (*Protocol for Instrumentation of Emulators*), el canal de
//! control que PCSX2 expone si se activa en Ajustes → Avanzado → PINE.
//!
//! Transporte (igual que el servidor de PCSX2):
//! - Windows: TCP en `127.0.0.1:<ranura>` (28011 por defecto).
//! - Linux y otros Unix: socket de dominio Unix en `$XDG_RUNTIME_DIR/pcsx2.sock` (en `/tmp` si la
//!   variable no existe); con una ranura distinta de la predeterminada se añade `.<ranura>`.
//!
//! Mensajes (enteros en little-endian):
//! - Petición: `u32 tamaño total` (incluye estos 4 bytes) · `u8 código` · argumentos.
//! - Respuesta: `u32 tamaño total` · `u8 resultado` (`0x00` correcto, `0xFF` error) · datos.
//! - Las cadenas se devuelven como `u32 longitud` (incluye el NUL final) · bytes · NUL.
//!
//! Solo se usan órdenes de lectura de estado y de guardado/carga de estado: NOVA no lee ni escribe
//! la memoria del juego.

use std::io::{Read, Write};
use std::time::Duration;

pub const DEFAULT_SLOT: u16 = 28011;

pub const MSG_VERSION: u8 = 0x08;
pub const MSG_SAVE_STATE: u8 = 0x09;
pub const MSG_LOAD_STATE: u8 = 0x0A;
pub const MSG_TITLE: u8 = 0x0B;
pub const MSG_ID: u8 = 0x0C;
pub const MSG_UUID: u8 = 0x0D;
pub const MSG_STATUS: u8 = 0x0F;

pub const RES_OK: u8 = 0x00;
pub const RES_FAIL: u8 = 0xFF;

const IO_TIMEOUT: Duration = Duration::from_secs(3);
/// Límite de una respuesta: las cadenas de PINE son cortas (versión, título, serie, CRC).
const MAX_REPLY: usize = 64 * 1024;

/// Estado de la máquina virtual según PINE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmuStatus {
    Running,
    Paused,
    Shutdown,
}

impl EmuStatus {
    fn from_u32(v: u32) -> Self {
        match v {
            0 => EmuStatus::Running,
            1 => EmuStatus::Paused,
            _ => EmuStatus::Shutdown,
        }
    }
}

/// Dónde escucha el servidor PINE de esa ranura.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Tcp(u16),
    #[cfg(unix)]
    Unix(std::path::PathBuf),
}

impl std::fmt::Display for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Endpoint::Tcp(p) => write!(f, "127.0.0.1:{p}"),
            #[cfg(unix)]
            Endpoint::Unix(p) => write!(f, "{}", p.display()),
        }
    }
}

/// Punto de conexión de PCSX2 para `slot`, como lo calcula el propio emulador.
pub fn endpoint(slot: u16) -> Endpoint {
    #[cfg(unix)]
    {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| "/tmp".into());
        let mut name = String::from("pcsx2.sock");
        if slot != DEFAULT_SLOT {
            name.push_str(&format!(".{slot}"));
        }
        Endpoint::Unix(dir.join(name))
    }
    #[cfg(not(unix))]
    {
        Endpoint::Tcp(slot)
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

fn connect(ep: &Endpoint) -> std::io::Result<Box<dyn Stream>> {
    match ep {
        Endpoint::Tcp(port) => {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], *port));
            let s = std::net::TcpStream::connect_timeout(&addr, IO_TIMEOUT)?;
            s.set_read_timeout(Some(IO_TIMEOUT))?;
            s.set_write_timeout(Some(IO_TIMEOUT))?;
            let _ = s.set_nodelay(true);
            Ok(Box::new(s))
        }
        #[cfg(unix)]
        Endpoint::Unix(path) => {
            let s = std::os::unix::net::UnixStream::connect(path)?;
            s.set_read_timeout(Some(IO_TIMEOUT))?;
            s.set_write_timeout(Some(IO_TIMEOUT))?;
            Ok(Box::new(s))
        }
    }
}

/// Codifica una petición.
pub fn encode(opcode: u8, args: &[u8]) -> Vec<u8> {
    let size = (4 + 1 + args.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_le_bytes());
    out.push(opcode);
    out.extend_from_slice(args);
    out
}

/// Envía una orden y devuelve los datos de la respuesta (sin cabecera). `Err` si no hay conexión,
/// la respuesta está mal formada o el emulador responde con error.
pub fn call(ep: &Endpoint, opcode: u8, args: &[u8]) -> Result<Vec<u8>, PineError> {
    let mut s = connect(ep).map_err(|e| PineError::Unreachable(e.to_string()))?;
    s.write_all(&encode(opcode, args)).map_err(|e| PineError::Unreachable(e.to_string()))?;
    s.flush().map_err(|e| PineError::Unreachable(e.to_string()))?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).map_err(|e| PineError::Protocol(format!("sin respuesta: {e}")))?;
    let total = u32::from_le_bytes(head) as usize;
    if !(5..=MAX_REPLY).contains(&total) {
        return Err(PineError::Protocol(format!("tamaño de respuesta no válido ({total})")));
    }
    let mut body = vec![0u8; total - 4];
    s.read_exact(&mut body).map_err(|e| PineError::Protocol(format!("respuesta incompleta: {e}")))?;
    match body[0] {
        RES_OK => Ok(body[1..].to_vec()),
        RES_FAIL => Err(PineError::Refused),
        other => Err(PineError::Protocol(format!("código de resultado desconocido 0x{other:02X}"))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PineError {
    /// No hay servidor PINE en ese punto (PCSX2 cerrado o PINE desactivado).
    Unreachable(String),
    /// El emulador rechazó la orden (p. ej. no hay juego en marcha).
    Refused,
    Protocol(String),
}

impl std::fmt::Display for PineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PineError::Unreachable(e) => write!(f, "sin conexión PINE ({e})"),
            PineError::Refused => write!(f, "el emulador rechazó la orden"),
            PineError::Protocol(e) => write!(f, "respuesta PINE no válida: {e}"),
        }
    }
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, PineError> {
    data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| PineError::Protocol("faltan datos".into()))
}

/// Decodifica una cadena PINE (`u32 longitud con NUL` · bytes).
pub fn decode_string(data: &[u8]) -> Result<String, PineError> {
    let len = u32_at(data, 0)? as usize;
    let bytes = data.get(4..4 + len).ok_or_else(|| PineError::Protocol("cadena incompleta".into()))?;
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    Ok(String::from_utf8_lossy(bytes).trim().to_string())
}

pub fn version(ep: &Endpoint) -> Result<String, PineError> {
    decode_string(&call(ep, MSG_VERSION, &[])?)
}

pub fn status(ep: &Endpoint) -> Result<EmuStatus, PineError> {
    Ok(EmuStatus::from_u32(u32_at(&call(ep, MSG_STATUS, &[])?, 0)?))
}

/// Número de serie del disco en marcha (p. ej. `SLUS-20312`).
pub fn game_id(ep: &Endpoint) -> Result<String, PineError> {
    decode_string(&call(ep, MSG_ID, &[])?)
}

/// CRC del juego en marcha, en hexadecimal.
pub fn game_crc(ep: &Endpoint) -> Result<String, PineError> {
    decode_string(&call(ep, MSG_UUID, &[])?)
}

pub fn title(ep: &Endpoint) -> Result<String, PineError> {
    decode_string(&call(ep, MSG_TITLE, &[])?)
}

/// Pide guardar en la ranura `slot`. PCSX2 responde al encolar la orden: el archivo se escribe
/// después, así que quien llama debe esperar a que aparezca completo.
pub fn save_state(ep: &Endpoint, slot: u8) -> Result<(), PineError> {
    call(ep, MSG_SAVE_STATE, &[slot]).map(|_| ())
}

pub fn load_state(ep: &Endpoint, slot: u8) -> Result<(), PineError> {
    call(ep, MSG_LOAD_STATE, &[slot]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format() {
        assert_eq!(encode(MSG_SAVE_STATE, &[99]), vec![6, 0, 0, 0, 0x09, 99]);
        assert_eq!(encode(MSG_VERSION, &[]), vec![5, 0, 0, 0, 0x08]);
        let s = [b"PCSX2 v2.2.0".len() as u8 + 1, 0, 0, 0].iter().copied().chain(*b"PCSX2 v2.2.0\0").collect::<Vec<_>>();
        assert_eq!(decode_string(&s).unwrap(), "PCSX2 v2.2.0");
        assert!(decode_string(&[9, 0, 0, 0, b'x']).is_err());
    }

    #[test]
    fn default_endpoint_follows_pcsx2() {
        match endpoint(DEFAULT_SLOT) {
            #[cfg(unix)]
            Endpoint::Unix(p) => assert!(p.ends_with("pcsx2.sock")),
            Endpoint::Tcp(p) => assert_eq!(p, DEFAULT_SLOT),
        }
        match endpoint(28012) {
            #[cfg(unix)]
            Endpoint::Unix(p) => assert!(p.to_string_lossy().ends_with("pcsx2.sock.28012")),
            Endpoint::Tcp(p) => assert_eq!(p, 28012),
        }
    }
}
