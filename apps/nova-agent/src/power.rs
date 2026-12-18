//! Notificaciones de energía de Windows para el coordinador de recuperación (QR-S).
//!
//! Se usa `PowerRegisterSuspendResumeNotification` con `DEVICE_NOTIFY_CALLBACK` (powrprof,
//! Windows 8+): funciona en procesos sin ventana como el agente. Las ventanas solo de mensajes no
//! reciben `WM_POWERBROADCAST`, por eso no se usa una ventana oculta.
//!
//! - `PBT_APMSUSPEND`: Windows va a suspender o hibernar. La devolución de llamada espera como
//!   máximo 1,5 s a que el motor registre las sesiones en el diario (Windows concede un tiempo
//!   limitado y no se debe retrasar la suspensión).
//! - `PBT_APMRESUMEAUTOMATIC`: el equipo volvió (siempre se envía, haya o no usuario). La
//!   reconciliación es idempotente, así que una notificación duplicada no cambia nada.
//!
//! Windows no indica si la transición fue S3, S0ix (Modern Standby) o S4: para la continuidad
//! no importa, porque en los tres casos los procesos se conservan y su identidad se verifica.

use std::ffi::c_void;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use nova_engine::recovery::PowerSignal;
use nova_engine::Engine;
use tokio::sync::mpsc;

type Msg = (PowerSignal, Option<std::sync::mpsc::Sender<()>>);
static TX: OnceLock<mpsc::UnboundedSender<Msg>> = OnceLock::new();

const DEVICE_NOTIFY_CALLBACK: u32 = 2;
const PBT_APMSUSPEND: u32 = 0x0004;
const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;
const SUSPEND_ACK_TIMEOUT: Duration = Duration::from_millis(1500);

type Callback = unsafe extern "system" fn(context: *mut c_void, kind: u32, setting: *mut c_void) -> u32;

#[repr(C)]
struct DeviceNotifySubscribeParameters {
    callback: Callback,
    context: *mut c_void,
}

#[link(name = "powrprof")]
extern "system" {
    fn PowerRegisterSuspendResumeNotification(flags: u32, recipient: *mut c_void, handle: *mut *mut c_void) -> u32;
}

fn send(signal: PowerSignal, ack: Option<std::sync::mpsc::Sender<()>>) -> bool {
    TX.get().is_some_and(|tx| tx.send((signal, ack)).is_ok())
}

/// Hilo del sistema: solo reenvía la señal (y, al suspender, espera brevemente la confirmación).
unsafe extern "system" fn on_power(_context: *mut c_void, kind: u32, _setting: *mut c_void) -> u32 {
    match kind {
        PBT_APMSUSPEND => {
            let (tx, rx) = std::sync::mpsc::channel();
            if send(PowerSignal::Suspending, Some(tx)) {
                let _ = rx.recv_timeout(SUSPEND_ACK_TIMEOUT);
            }
        }
        PBT_APMRESUMEAUTOMATIC => {
            send(PowerSignal::Resumed, None);
        }
        _ => {}
    }
    0
}

/// Registra las notificaciones y entrega cada señal al motor.
pub fn start(engine: Arc<Engine>) {
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    if TX.set(tx).is_err() {
        return;
    }
    tokio::spawn(async move {
        while let Some((signal, ack)) = rx.recv().await {
            engine.on_power(signal).await;
            if let Some(a) = ack {
                let _ = a.send(());
            }
        }
    });
    // Los parámetros deben vivir mientras dure el registro (todo el proceso).
    let params: &'static mut DeviceNotifySubscribeParameters =
        Box::leak(Box::new(DeviceNotifySubscribeParameters { callback: on_power, context: std::ptr::null_mut() }));
    let mut handle: *mut c_void = std::ptr::null_mut();
    // SAFETY: `params` es 'static y `handle` es una variable local.
    let r = unsafe {
        PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, (params as *mut DeviceNotifySubscribeParameters).cast(), &mut handle)
    };
    if r == 0 {
        tracing::info!("notificaciones de suspensión/hibernación de Windows activas");
    } else {
        // Sin notificaciones, el vigilante detecta igualmente la vuelta por el salto de reloj.
        tracing::warn!(code = r, "no se pudieron registrar las notificaciones de energía; se usará la detección por salto de reloj");
    }
}
