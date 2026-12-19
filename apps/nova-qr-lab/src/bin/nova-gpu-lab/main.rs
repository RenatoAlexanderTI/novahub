//! NOVA QR-X GPU Pressure Lab: el proceso que mide la GPU y, solo si se le pide, reserva VRAM
//! **propia** para ver si Windows mueve la de un proceso suspendido.
//!
//!   nova-gpu-lab info [--json]            # tarjetas, presupuesto y fuentes de datos
//!   nova-gpu-lab monitor [--seconds N] [--pid P]...
//!                                         # solo mide (modo PASSIVE)
//!   nova-gpu-lab bench [--cycles N] [--max MB] [--step MB]
//!                                         # reserva y libera memoria propia; tiempos
//!   nova-gpu-lab run [--game MB] [--max MB] [--step MB] [--hold MS] [--timeout MS]
//!                    [--min-free MB] [--allow-full-vram [--over-free MB]] [--external PID]...
//!                                         # experimento completo (modo CONTROLLED)
//!   nova-gpu-lab agent                    # lo usa NOVA Agent: petición y progreso en JSON
//!
//! Los informes van a `--out CARPETA` (de fábrica, `target/gpu-lab`). Ctrl+C termina el proceso y
//! Windows recupera su memoria; el juego de prueba termina con él.
//!
//! `--external` **no** suspende ni reanuda nada: solo lee los contadores de esos procesos.

#[cfg(not(windows))]
fn main() {
    eprintln!("nova-gpu-lab solo funciona en Windows: mide y usa la memoria de vídeo con DXGI y Direct3D 12.");
    std::process::exit(2);
}

#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod nvml;
#[cfg(windows)]
mod testgame;

#[cfg(windows)]
fn main() {
    std::process::exit(lab::main());
}

#[cfg(windows)]
mod lab {
    use std::cell::Cell;
    use std::io::{BufRead, Write};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use nova_gpulab::experiment::{Lab, Rig, Subject, Timing};
    use nova_gpulab::model::{pick_adapter, Budget, LabInfo, Mode, Phase, Sample, Sources};
    use nova_gpulab::pressure::{Control, GpuMemory, Observer, Op};
    use nova_gpulab::protocol::{LabMessage, LabRequest, Target, CANCEL};
    use nova_gpulab::report::{self, Report};
    use nova_gpulab::safety::{Limits, StopReason, MAX_TIMEOUT_MS};
    use nova_gpulab::telemetry::{Probe, WindowsTelemetry};
    use nova_gpulab::{human, MB};
    use nova_memory::gpu::{self as counters, Luid};
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

    use crate::gpu::{self, Adapter, NoMemory, VideoBlocks};
    use crate::nvml::Nvml;
    use crate::testgame::{self, TestGame};

    /// Sin señales de vida durante este tiempo, el proceso se termina y Windows libera su memoria.
    const STALL_MS: u64 = 20_000;

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let res = match args.first().map(String::as_str) {
            Some("info") => info_cmd(args.iter().any(|a| a == "--json")),
            Some("agent") => agent_cmd(&args[1..]),
            Some("testgame") => {
                let n = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());
                let (Some(high), Some(low), Some(bytes)) = (n(1), n(2), n(3)) else { return 2 };
                return testgame::main(Luid { high: high as u32, low: low as u32 }, bytes);
            }
            Some(c @ ("monitor" | "bench" | "run")) => Cli::parse(&args[1..]).and_then(|cli| match c {
                "monitor" => cli.monitor(),
                "bench" => cli.bench(),
                _ => cli.run(),
            }),
            _ => Err("Uso: nova-gpu-lab info | monitor | bench | run (ver docs/QRX_GPU_PRESSURE_BENCHMARKS.md)".into()),
        };
        match res {
            Ok(ok) => i32::from(!ok),
            Err(e) => {
                eprintln!("{e}");
                2
            }
        }
    }

    // ------------------------------------------------------------ sistema

    fn reg_string(name: windows::core::PCWSTR) -> Option<String> {
        let mut buf = [0u16; 128];
        let mut len = std::mem::size_of_val(&buf) as u32;
        // SAFETY: búfer local con su tamaño en bytes.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
                name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut len),
            )
        };
        (r.0 == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }

    fn os() -> String {
        let build = reg_string(w!("CurrentBuildNumber")).unwrap_or_default();
        // El nombre del registro sigue diciendo «Windows 10» en Windows 11.
        let name = if build.parse::<u32>().is_ok_and(|b| b >= 22_000) { "Windows 11" } else { "Windows 10" };
        format!("{name} ({build})")
    }

    struct Session {
        info: LabInfo,
        adapter: Option<Adapter>,
        nvml: Option<Nvml>,
    }

    impl Probe for Session {
        fn budget(&self) -> Option<Budget> {
            self.adapter.as_ref()?.budget()
        }
        fn nvml_used(&self) -> Option<u64> {
            self.nvml.as_ref()?.used()
        }
    }

    impl Session {
        fn open() -> Result<Self, String> {
            let adapters = gpu::adapters().map_err(|e| format!("DXGI no respondió: {e}"))?;
            let selected = pick_adapter(&adapters);
            let chosen = adapters.iter().find(|a| Some(a.index) == selected);
            let adapter = chosen.and_then(|a| Adapter::open(a.luid).ok());
            let nvml = chosen.and_then(Nvml::open);
            let memory = chosen.and_then(|a| counters::adapter_snapshot(a.luid)).map(|s| s.adapter);
            let budget = adapter.as_ref().and_then(Adapter::budget);
            let sources = Sources { dxgi: budget.is_some(), pdh: memory.is_some(), nvml: nvml.is_some(), etw: false };
            Ok(Self { info: LabInfo { selected, budget, memory, os: os(), sources, adapters }, adapter, nvml })
        }
    }

    fn info_cmd(json: bool) -> Result<bool, String> {
        let s = Session::open()?;
        if json {
            println!("{}", serde_json::to_string(&s.info).map_err(|e| e.to_string())?);
            return Ok(true);
        }
        println!("{}", s.info.os);
        for a in &s.info.adapters {
            println!(
                "{} {} — VRAM {} · RAM compartida hasta {} · controlador {} · LUID {:#x}:{:#x}{}",
                if Some(a.index) == s.info.selected { "*" } else { " " },
                a.name,
                human(a.dedicated_video_memory),
                human(a.shared_system_memory),
                a.driver.as_deref().unwrap_or("desconocido"),
                a.luid.high,
                a.luid.low,
                if a.software { " · por software" } else { "" }
            );
        }
        if let Some(b) = s.info.budget {
            println!("Presupuesto para un proceso nuevo: {} (tarjeta) · {} (RAM)", human(b.local.budget), human(b.non_local.budget));
        }
        if let Some(m) = s.info.memory {
            println!("En uso ahora: {} dedicada · {} compartida", human(m.dedicated), human(m.shared));
        }
        let on = |b| if b { "sí" } else { "no" };
        let x = &s.info.sources;
        println!("Fuentes: DXGI {} · contadores de Windows {} · NVML {} · ETW no (exige administrador)", on(x.dxgi), on(x.pdh), on(x.nvml));
        Ok(true)
    }

    // ------------------------------------------------------------ reloj, cancelación y vigilante

    const RUN: u8 = 0;
    const CANCELLED: u8 = 1;
    const LOST: u8 = 2;

    struct Live {
        clock: Instant,
        flag: Arc<AtomicU8>,
        beat: Arc<AtomicU64>,
    }

    impl Live {
        fn start() -> Self {
            let me = Self { clock: Instant::now(), flag: Arc::new(AtomicU8::new(RUN)), beat: Arc::new(AtomicU64::new(0)) };
            let (clock, beat) = (me.clock, Arc::clone(&me.beat));
            // Una llamada al controlador gráfico puede no volver nunca: entonces se sale del proceso.
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(500));
                let now = clock.elapsed().as_millis() as u64;
                if now.saturating_sub(beat.load(Ordering::Relaxed)) > STALL_MS {
                    eprintln!("El laboratorio dejó de responder: se cierra para que Windows libere su memoria.");
                    std::process::exit(3);
                }
            });
            me
        }

        /// La entrada estándar manda: `cancel` cancela y su cierre equivale a perder al agente.
        fn listen(&self, input: std::io::Stdin) {
            let flag = Arc::clone(&self.flag);
            std::thread::spawn(move || {
                for l in input.lock().lines().map_while(Result::ok) {
                    if l.trim() == CANCEL {
                        flag.store(CANCELLED, Ordering::SeqCst);
                        return;
                    }
                }
                let _ = flag.compare_exchange(RUN, LOST, Ordering::SeqCst, Ordering::SeqCst);
            });
        }
        fn alive(&self) {
            self.beat.store(self.now_ms(), Ordering::Relaxed);
        }
    }

    impl Control for Live {
        fn now_ms(&self) -> u64 {
            self.clock.elapsed().as_millis() as u64
        }
        fn sleep(&mut self, ms: u64) {
            self.alive();
            std::thread::sleep(Duration::from_millis(ms));
            self.alive();
        }
        fn interrupted(&self) -> Option<StopReason> {
            self.alive();
            match self.flag.load(Ordering::SeqCst) {
                CANCELLED => Some(StopReason::Cancelled),
                LOST => Some(StopReason::ControlLost),
                _ => None,
            }
        }
    }

    // ------------------------------------------------------------ ejecutar

    /// Prepara el juego de prueba (si hace falta), los recursos y la telemetría, y ejecuta.
    fn execute(s: &Session, req: &LabRequest, timing: Timing, live: &mut Live, out: &mut dyn Observer) -> Result<Report, String> {
        let a = s.info.adapter().ok_or("No hay ninguna tarjeta con VRAM dedicada.")?;
        if req.mode == Mode::Controlled {
            req.limits.validate(Some(a))?;
        }
        if req.observe_ms > MAX_TIMEOUT_MS {
            return Err("Observar no puede durar más de 120 segundos.".into());
        }
        let mut game = match (&req.target, req.mode) {
            (Target::TestGame { bytes }, Mode::Controlled) => {
                // El juego de prueba también deja sitio: no puede llenar la tarjeta él solo.
                let used = s.info.memory.ok_or("Windows no da las mediciones de la GPU.")?.dedicated;
                let free = a.dedicated_video_memory.saturating_sub(used);
                if *bytes < 64 * MB || bytes + req.limits.min_free_vram > free {
                    return Err(format!(
                        "El juego de prueba necesita entre 64 MB y {}.",
                        human(free.saturating_sub(req.limits.min_free_vram))
                    ));
                }
                live.alive();
                Some(TestGame::launch(a.luid, *bytes)?)
            }
            _ => None,
        };
        live.alive();
        let target_pids = match (&req.target, &game) {
            (Target::External { pids, .. }, _) => pids.clone(),
            (_, Some(g)) => vec![g.pid()],
            _ => vec![],
        };
        let mut blocks: Box<dyn GpuMemory> = match (req.mode, &s.adapter) {
            (Mode::Controlled, Some(ad)) => Box::new(VideoBlocks::new(ad).map_err(|e| format!("Direct3D 12 no está disponible: {e}"))?),
            _ => Box::new(NoMemory),
        };
        let mut telemetry = WindowsTelemetry { luid: a.luid, lab_pid: std::process::id(), target_pids, probe: s, clock: live.clock };
        let lab = Lab { info: &s.info, request: req, timing, simulated: false };
        let rig = Rig { gpu: blocks.as_mut(), telemetry: &mut telemetry, control: live };
        Ok(lab.run(game.as_mut().map(|g| g as &mut dyn Subject), rig, out))
    }

    // ------------------------------------------------------------ NOVA Agent

    fn send(m: &LabMessage) {
        let mut o = std::io::stdout().lock();
        let _ = serde_json::to_writer(&mut o, m);
        let _ = o.write_all(b"\n");
        let _ = o.flush();
    }

    #[derive(Default)]
    struct Stream(Cell<Option<Phase>>);

    impl Observer for Stream {
        fn sample(&mut self, s: &Sample) {
            if self.0.replace(Some(s.phase)) != Some(s.phase) {
                send(&LabMessage::Phase { phase: s.phase });
            }
            send(&LabMessage::Sample { sample: s.clone() });
        }
        fn op(&mut self, op: Op) {
            send(&LabMessage::Op { op });
        }
    }

    fn agent_cmd(args: &[String]) -> Result<bool, String> {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
        let req: LabRequest = serde_json::from_str(&line).map_err(|e| format!("Petición no válida: {e}"))?;
        let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)).map(PathBuf::from);
        let mut live = Live::start();
        live.listen(std::io::stdin());
        let r = Session::open().and_then(|s| execute(&s, &req, Timing::default(), &mut live, &mut Stream::default()));
        match r {
            Ok(r) => {
                if let Some(Err(e)) = out.map(|d| report::save(&r, &d)) {
                    eprintln!("No se pudo guardar el informe: {e}");
                }
                send(&LabMessage::Finished { report: Box::new(r) });
                Ok(true)
            }
            Err(message) => {
                send(&LabMessage::Failed { message });
                Ok(false)
            }
        }
    }

    // ------------------------------------------------------------ línea de órdenes

    struct Cli {
        limits: Limits,
        game: u64,
        cycles: u32,
        seconds: u64,
        pids: Vec<u32>,
        out: PathBuf,
    }

    impl Cli {
        fn parse(args: &[String]) -> Result<Self, String> {
            let mut c = Self {
                limits: Limits::default(),
                game: 1024 * MB,
                cycles: 3,
                seconds: 10,
                pids: vec![],
                out: PathBuf::from("target/gpu-lab"),
            };
            let mut it = args.iter();
            while let Some(a) = it.next() {
                if a == "--allow-full-vram" {
                    c.limits.allow_full_vram = true;
                    continue;
                }
                let v = it.next().ok_or_else(|| format!("Falta el valor de {a}."))?;
                let n = || v.parse::<u64>().map_err(|_| format!("{a} espera un número, no «{v}»."));
                match a.as_str() {
                    "--max" => c.limits.max_bytes = n()? * MB,
                    "--step" => c.limits.step_bytes = n()? * MB,
                    "--interval" => c.limits.step_interval_ms = n()?,
                    "--hold" => c.limits.hold_ms = n()?,
                    "--timeout" => c.limits.timeout_ms = n()?,
                    "--min-free" => c.limits.min_free_vram = n()? * MB,
                    "--over-free" => c.limits.max_over_free = n()? * MB,
                    "--budget-margin" => c.limits.budget_margin = n()? * MB,
                    "--min-ram" => c.limits.min_ram_available = n()? * MB,
                    "--game" => c.game = n()? * MB,
                    "--cycles" => c.cycles = n()?.clamp(1, 20) as u32,
                    "--seconds" => c.seconds = n()?,
                    "--pid" | "--external" => c.pids.push(n()? as u32),
                    "--out" => c.out = PathBuf::from(v),
                    _ => return Err(format!("Opción desconocida: {a}")),
                }
            }
            Ok(c)
        }

        fn external(&self) -> Option<Target> {
            (!self.pids.is_empty()).then(|| Target::External { pids: self.pids.clone(), label: format!("Procesos {:?}", self.pids) })
        }

        fn monitor(self) -> Result<bool, String> {
            let target = self.external().unwrap_or(Target::None);
            self.go(Mode::Passive, target, Timing { interval_ms: 500, ..Default::default() }).map(|_| true)
        }

        fn run(self) -> Result<bool, String> {
            let target = self.external().unwrap_or(Target::TestGame { bytes: self.game });
            let r = self.go(Mode::Controlled, target, Timing::default())?;
            Ok(r.errors.is_empty() && r.pressure.as_ref().is_none_or(|p| !p.stop.is_error()))
        }

        fn bench(mut self) -> Result<bool, String> {
            self.limits.hold_ms = 400;
            self.limits.step_interval_ms = 20;
            let timing = Timing { settle_ms: 600, interval_ms: 100, ..Default::default() };
            let mut ok = true;
            for i in 1..=self.cycles {
                println!("Ciclo {i} de {}", self.cycles);
                let r = self.go(Mode::Controlled, Target::None, timing)?;
                ok &= r.pressure.as_ref().is_some_and(|p| p.released && !p.stop.is_error());
            }
            Ok(ok)
        }

        fn go(&self, mode: Mode, target: Target, timing: Timing) -> Result<Report, String> {
            let s = Session::open()?;
            let req = LabRequest { mode, target, limits: self.limits.clone(), observe_ms: self.seconds * 1000 };
            let mut live = Live::start();
            let r = execute(&s, &req, timing, &mut live, &mut Screen::default())?;
            print_report(&r);
            let saved = report::save(&r, &self.out).map_err(|e| format!("No se pudo guardar el informe: {e}"))?;
            println!("Informe: {}\n", saved.json.display());
            Ok(r)
        }
    }

    #[derive(Default)]
    struct Screen {
        phase: Option<Phase>,
        last: u64,
    }

    impl Observer for Screen {
        fn sample(&mut self, s: &Sample) {
            if self.phase == Some(s.phase) && s.t_ms.saturating_sub(self.last) < 1_000 {
                return;
            }
            (self.phase, self.last) = (Some(s.phase), s.t_ms);
            let h = |v: Option<u64>| v.map(human).unwrap_or_else(|| "—".into());
            println!(
                "{:>6} ms {:<9} tarjeta {:>7} · observado {:>7} ded / {:>7} comp · laboratorio {:>7} de {:>7} · presupuesto {:>7} · RAM libre {:>7}",
                s.t_ms,
                s.phase.key(),
                h(s.adapter.map(|a| a.dedicated)),
                h(s.target.map(|a| a.dedicated)),
                h(s.target.map(|a| a.shared)),
                h(s.lab.map(|a| a.dedicated)),
                human(s.experimental),
                h(s.budget.map(|b| b.local.budget)),
                h(s.ram_available),
            );
        }
        fn op(&mut self, op: Op) {
            if op.what != "ALLOCATE" || op.error.is_some() {
                println!(
                    "          {} {} {}",
                    op.what,
                    op.took_ms.map(|t| format!("{t} ms")).unwrap_or_default(),
                    op.error.unwrap_or_default()
                );
            }
        }
    }

    fn print_report(r: &Report) {
        if let Some(p) = &r.pressure {
            println!(
                "Presión: {} en {} reservas ({} ms) · liberar {} ms · {}",
                human(p.peak_bytes),
                p.steps,
                p.allocate_ms,
                p.release_ms,
                p.message
            );
        }
        if let Some(x) = &r.recovery {
            let f = |f: &Option<report::FrameStats>| {
                f.map(|f| format!("{:.2}/{:.2}/{:.2} ms", f.median_ms, f.p95_ms, f.max_ms)).unwrap_or_else(|| "—".into())
            };
            println!(
                "Reanudar: {} ms · VRAM de vuelta en {} · contenido intacto: {} · fotograma mediana/p95/máx: antes {} · primer segundo {} · después {}",
                x.resume_ms.unwrap_or(0),
                match (x.vram_back_ms, x.missing_at_resume) {
                    (Some(m), _) => format!("{m} ms"),
                    (None, Some(m)) if m < 64 * MB => "0 ms (no salió)".into(),
                    _ => "más del plazo".into(),
                },
                x.content_intact.map_or("no comprobado", |b| if b { "sí" } else { "NO" }),
                f(&x.frames_before),
                f(&x.frames_first_second),
                f(&x.frames_settled)
            );
        }
        println!("Resultado: {:?} (confianza {:?})", r.verdict.outcome, r.verdict.confidence);
        for x in &r.verdict.reasons {
            println!("  {x}");
        }
    }
}
