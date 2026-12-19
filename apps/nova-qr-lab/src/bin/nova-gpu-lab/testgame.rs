//! Juego de prueba: un proceso aparte que llena VRAM con contenido conocido y la usa unas 60 veces
//! por segundo. El laboratorio lo suspende y lo reanuda **desde fuera**, como NOVA con un juego; él
//! no colabora ni sabe que se le suspende.
//!
//! Al final lee toda su VRAM de vuelta y la compara byte a byte con lo que escribió.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nova_gpulab::experiment::Subject;
use nova_gpulab::report::{FrameStats, Recovery};
use nova_gpulab::MB;
use nova_memory::gpu::Luid;
use nova_restore::process::{ProcessController, SuspendReceipt};
use nova_restore::{native_platform, tree};
use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::JobObjects::*;

use crate::gpu::{with_mapped, Adapter, Device};

const BLOCK: u64 = 64 * MB;
/// Lo que cada «fotograma» copia de cada bloque.
const SLICE: u64 = MB;

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Say {
    Ready { bytes: u64 },
    Checked { recovery: Recovery },
    Failed { message: String },
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn say(m: &Say) {
    let mut o = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut o, m);
    let _ = o.write_all(b"\n");
    let _ = o.flush();
}

// ---------------------------------------------------------------- el proceso de prueba

/// Contenido del bloque `i`: distinto en cada bloque y en cada página.
fn stamp(base: &mut [u8], i: u64) {
    for (p, page) in base.chunks_mut(64 * 1024).enumerate() {
        page[..16].copy_from_slice(&[i.to_le_bytes(), (p as u64 ^ 0x9E37_79B9_7F4A_7C15).to_le_bytes()].concat());
    }
}

fn base_pattern() -> Vec<u8> {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut page = Vec::with_capacity(64 * 1024);
    while page.len() < 64 * 1024 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        page.extend_from_slice(&x.to_le_bytes());
    }
    page.repeat((BLOCK / (64 * 1024)) as usize)
}

/// Punto de entrada del proceso hijo.
pub fn main(luid: Luid, bytes: u64) -> i32 {
    match play(luid, bytes) {
        Ok(()) => 0,
        Err(message) => {
            say(&Say::Failed { message });
            1
        }
    }
}

fn play(luid: Luid, bytes: u64) -> Result<(), String> {
    let e = |e: windows::core::Error| e.to_string();
    let mut dev = Adapter::open(luid).and_then(|a| Device::new(&a)).map_err(e)?;
    let mut pattern = base_pattern();
    let mut blocks = Vec::new();
    {
        let upload = dev.buffer(BLOCK, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ).map_err(e)?;
        for i in 0..bytes.div_ceil(BLOCK) {
            stamp(&mut pattern, i);
            with_mapped(&upload, BLOCK, |m| m.copy_from_slice(&pattern)).map_err(e)?;
            let b = dev.video(BLOCK).map_err(e)?;
            dev.copy(&[(&b, 0, &upload, 0, BLOCK)]).map_err(|s| s.message())?;
            blocks.push(b);
        }
    }
    let scratch = dev.video(SLICE).map_err(e)?;
    say(&Say::Ready { bytes: blocks.len() as u64 * BLOCK });

    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });

    // (inicio Unix, duración) de cada fotograma.
    let mut frames: Vec<(u64, f64)> = Vec::new();
    let mut n = 0u64;
    loop {
        let (at, t) = (unix_ms(), Instant::now());
        let offset = (n * SLICE) % BLOCK;
        let ops: Vec<_> = blocks.iter().map(|b| (&scratch, 0, b, offset, SLICE)).collect();
        dev.copy(&ops).map_err(|s| s.message())?;
        frames.push((at, t.elapsed().as_secs_f64() * 1000.0));
        n += 1;
        match rx.recv_timeout(Duration::from_millis(16).saturating_sub(t.elapsed())) {
            Err(RecvTimeoutError::Timeout) => {}
            // Se cerró el canal: el laboratorio terminó o desapareció.
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(line) => {
                let mut it = line.split_whitespace().skip(1).filter_map(|x| x.parse::<u64>().ok());
                let (Some(suspended), Some(resumed)) = (it.next(), it.next()) else { return Ok(()) };
                let mut r = split_frames(&frames, suspended, resumed);
                r.device_ok = Some(dev.alive().is_ok());
                r.content_intact = Some(verify_blocks(&mut dev, &blocks, &mut pattern)?);
                say(&Say::Checked { recovery: r });
            }
        }
    }
}

/// Reparte los fotogramas. El que estaba en curso al suspender cuenta desde la reanudación: es la
/// espera que notaría el jugador.
fn split_frames(frames: &[(u64, f64)], suspended: u64, resumed: u64) -> Recovery {
    let (mut before, mut first, mut settled) = (vec![], vec![], vec![]);
    for &(at, ms) in frames {
        let end = at as f64 + ms;
        if end <= suspended as f64 {
            // Solo lo último: al abrirse, la tarjeta aún va a la frecuencia de la carga inicial.
            if at + 1_500 >= suspended {
                before.push(ms);
            }
        } else if at < resumed {
            if end > resumed as f64 {
                first.push(end - resumed as f64);
            }
        } else if at < resumed + 1_000 {
            first.push(ms);
        } else {
            settled.push(ms);
        }
    }
    Recovery {
        frames_before: FrameStats::of(before),
        frames_first_second: FrameStats::of(first),
        frames_settled: FrameStats::of(settled),
        ..Default::default()
    }
}

fn verify_blocks(dev: &mut Device, blocks: &[ID3D12Resource], pattern: &mut [u8]) -> Result<bool, String> {
    let back = dev.buffer(BLOCK, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST).map_err(|e| e.to_string())?;
    for (i, b) in blocks.iter().enumerate() {
        dev.copy(&[(&back, 0, b, 0, BLOCK)]).map_err(|s| s.message())?;
        stamp(pattern, i as u64);
        if !with_mapped(&back, BLOCK, |m| *m == *pattern).map_err(|e| e.to_string())? {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------- quien lo lanza

/// Si el laboratorio muere por lo que sea, Windows termina también el juego de prueba: nunca queda
/// un proceso suspendido sin dueño.
struct KillOnClose(HANDLE);

impl KillOnClose {
    fn new(child: &Child) -> windows::core::Result<Self> {
        // SAFETY: objeto de trabajo propio y estructura local del tamaño indicado.
        unsafe {
            let job = Self(CreateJobObjectW(None, PCWSTR::null())?);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            )?;
            AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()))?;
            Ok(job)
        }
    }
}

impl Drop for KillOnClose {
    fn drop(&mut self) {
        // SAFETY: se cierra una vez.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct TestGame {
    child: Child,
    input: Option<ChildStdin>,
    said: Receiver<Say>,
    controller: ProcessController,
    receipt: Option<SuspendReceipt>,
    suspended_at: u64,
    resumed_at: u64,
    pub bytes: u64,
    _job: KillOnClose,
}

impl TestGame {
    pub fn launch(luid: Luid, bytes: u64) -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(exe)
            .args(["testgame", &luid.high.to_string(), &luid.low.to_string(), &bytes.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn()
            .map_err(|e| format!("No se pudo abrir el juego de prueba: {e}"))?;
        let job = KillOnClose::new(&child).map_err(|e| {
            let _ = child.kill();
            format!("No se pudo vincular el juego de prueba al laboratorio: {e}")
        })?;
        let out = BufReader::new(child.stdout.take().ok_or("sin salida")?);
        let (tx, said) = mpsc::channel();
        std::thread::spawn(move || {
            for l in out.lines().map_while(Result::ok) {
                if let Ok(m) = serde_json::from_str(&l) {
                    if tx.send(m).is_err() {
                        break;
                    }
                }
            }
        });
        let mut game = Self {
            input: child.stdin.take(),
            child,
            said,
            controller: ProcessController::new(native_platform()),
            receipt: None,
            suspended_at: 0,
            resumed_at: 0,
            bytes: 0,
            _job: job,
        };
        match game.said.recv_timeout(Duration::from_secs(60)) {
            Ok(Say::Ready { bytes }) => game.bytes = bytes,
            Ok(Say::Failed { message }) => return Err(format!("El juego de prueba falló: {message}")),
            _ => return Err("El juego de prueba no respondió.".into()),
        }
        Ok(game)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Subject for TestGame {
    fn suspend(&mut self) -> Result<(), String> {
        let snap = self.controller.platform().snapshot();
        let ids = tree::ids(&tree::game_tree(&snap, None, &[self.pid()]));
        if ids.is_empty() {
            return Err("el proceso ya no existe".into());
        }
        self.suspended_at = unix_ms();
        // La misma suspensión que usa Quick Resume, con su recorte de memoria residente.
        self.receipt = Some(self.controller.suspend_tree(&ids, true).map_err(|e| e.to_string())?);
        Ok(())
    }

    fn resume(&mut self) -> Result<u64, String> {
        let Some(r) = self.receipt.take() else { return Err("no estaba suspendido".into()) };
        let t = Instant::now();
        self.resumed_at = unix_ms();
        let rep = self.controller.resume(&r).map_err(|e| e.to_string())?;
        if !rep.gone.is_empty() {
            return Err("el proceso terminó mientras estaba suspendido".into());
        }
        Ok(t.elapsed().as_millis() as u64)
    }

    fn self_check(&mut self) -> Option<Recovery> {
        let input = self.input.as_mut()?;
        writeln!(input, "check {} {}", self.suspended_at, self.resumed_at).ok()?;
        match self.said.recv_timeout(Duration::from_secs(60)) {
            Ok(Say::Checked { recovery }) => Some(recovery),
            // Falló o no contesta tras volver: su dispositivo no sobrevivió.
            _ => Some(Recovery { device_ok: Some(false), ..Default::default() }),
        }
    }
}

impl Drop for TestGame {
    fn drop(&mut self) {
        if let Some(r) = self.receipt.take() {
            let _ = self.controller.resume(&r);
        }
        self.input.take(); // cierra el canal: termina solo
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frozen_frame_counts_from_the_resume() {
        let r = split_frames(&[(0, 5.0), (90, 5_030.0), (5_120, 4.0), (6_500, 5.0)], 100, 5_000);
        assert_eq!(r.frames_before.unwrap().frames, 1);
        let first = r.frames_first_second.unwrap();
        assert_eq!((first.frames, first.max_ms), (2, 120.0));
        assert_eq!(r.frames_settled.unwrap().frames, 1);
    }

    #[test]
    fn every_block_and_page_is_different() {
        let mut a = base_pattern();
        let mut b = a.clone();
        stamp(&mut a, 1);
        stamp(&mut b, 2);
        assert_ne!(a, b);
        assert_ne!(a[..65_536], a[65_536..131_072]);
    }
}
