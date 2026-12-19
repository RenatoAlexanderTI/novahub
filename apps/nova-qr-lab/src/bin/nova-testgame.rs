//! Programa de prueba controlado: simula la forma de un juego (proceso principal + proceso hijo,
//! varios hilos, memoria ocupada) y escribe un latido con un contador en memoria.
//! Si el proceso se congela, el latido se detiene; al reanudar, el contador continúa desde donde
//! estaba (mismo proceso, mismo estado en memoria).
//!
//! Uso: nova-testgame <carpeta-latidos> [--child] [--window | --window-child] [--multi]
//!
//! `--window`: el proceso principal abre una ventana real («NOVA TestGame»). `--window-child`: la
//! ventana la abre el proceso hijo (juegos cuya ventana no es del proceso principal). Solo Windows;
//! sirve para probar la recuperación de la ventana y del primer plano (`nova-qr-lab focus`).
//! `--multi`: además de la principal abre una ventana secundaria con título («panel»), una
//! ventana de herramientas y un diálogo con dueño (la principal), como algunos juegos y lanzadores
//! (`nova-qr-lab hide`).
//! `--ram MB`: el proceso principal ocupa esa memoria (media página aleatoria y media repetida) y la
//! recorre sin parar, para medir cuánta queda libre al suspender (`nova-qr-lab ram`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(args.get(1).expect("carpeta de latidos"));
    let child = args.iter().any(|a| a == "--child");
    let window_main = args.iter().any(|a| a == "--window");
    let window_child = args.iter().any(|a| a == "--window-child");
    let multi = args.iter().any(|a| a == "--multi");
    std::fs::create_dir_all(&dir).expect("carpeta");

    if !child {
        let exe = std::env::current_exe().expect("exe");
        let mut cmd = std::process::Command::new(exe);
        // Sin heredar la consola: un hijo que sobreviva no debe bloquear la salida de quien lanzó la prueba.
        cmd.arg(&dir).arg("--child");
        if window_child {
            cmd.arg("--window-child");
        }
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let _ = cmd.spawn();
    }

    // ~200 MB de memoria tocada para que el recorte de working set sea medible.
    let mut ballast = vec![0u8; 200 * 1024 * 1024];
    for i in (0..ballast.len()).step_by(4096) {
        ballast[i] = (i % 251) as u8;
    }

    let ram = args.iter().position(|a| a == "--ram").and_then(|i| args.get(i + 1)?.parse::<usize>().ok());
    if let Some(mb) = ram.filter(|_| !child) {
        std::thread::spawn(move || {
            let mut x = 88_172_645_463_325_252u64;
            let mut data = vec![0u64; mb << 17];
            for (i, w) in data.iter_mut().enumerate() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *w = if i % 512 < 256 { x } else { (i / 512) as u64 };
            }
            loop {
                for page in data.chunks(512) {
                    std::hint::black_box(page[0]);
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    }

    let counter = Arc::new(AtomicU64::new(0));
    for _ in 0..4 {
        let c = Arc::clone(&counter);
        std::thread::spawn(move || loop {
            c.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(5));
        });
    }
    let name = if child { "child" } else { "main" };
    let file = dir.join(format!("{name}.beat"));
    let beat = move || loop {
        let v = counter.load(Ordering::Relaxed);
        let _ = std::fs::write(&file, format!("{} {} {}", std::process::id(), v, ballast[4096]));
        std::thread::sleep(Duration::from_millis(100));
    };
    let wants_window = (window_main && !child) || (window_child && child);
    if wants_window {
        std::thread::spawn(beat);
        window::run(if child { "NOVA TestGame (hijo)" } else { "NOVA TestGame" }, multi);
    } else {
        beat();
    }
}

#[cfg(any(windows, nova_check_windows))]
mod window {
    //! Ventana Win32 mínima con bucle de mensajes (como la de un juego en modo ventana).
    type Hwnd = isize;

    #[repr(C)]
    struct WndClassExW {
        size: u32,
        style: u32,
        proc_: extern "system" fn(Hwnd, u32, usize, isize) -> isize,
        cls_extra: i32,
        wnd_extra: i32,
        instance: isize,
        icon: isize,
        cursor: isize,
        background: isize,
        menu_name: *const u16,
        class_name: *const u16,
        icon_sm: isize,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        w: usize,
        l: isize,
        time: u32,
        x: i32,
        y: i32,
        private: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassExW(c: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: isize,
            inst: isize,
            param: isize,
        ) -> Hwnd;
        fn DefWindowProcW(h: Hwnd, m: u32, w: usize, l: isize) -> isize;
        fn GetMessageW(m: *mut Msg, h: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(m: *const Msg) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn ShowWindow(h: Hwnd, cmd: i32) -> i32;
        fn PostQuitMessage(code: i32);
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
    }

    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    const WS_POPUP_CAPTION: u32 = 0x8000_0000 | 0x00C0_0000; // WS_POPUP | WS_CAPTION
    const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
    const WM_DESTROY: u32 = 0x0002;
    const COLOR_WINDOW: isize = 5;

    extern "system" fn proc_(h: Hwnd, m: u32, w: usize, l: isize) -> isize {
        if m == WM_DESTROY {
            // SAFETY: llamada estándar.
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        // SAFETY: procedimiento por defecto.
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn run(title: &str, multi: bool) {
        let class = wide("NovaTestGameWindow");
        let title = wide(title);
        // SAFETY: estructuras locales válidas durante las llamadas; bucle de mensajes estándar.
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let wc = WndClassExW {
                size: std::mem::size_of::<WndClassExW>() as u32,
                style: 0,
                proc_,
                cls_extra: 0,
                wnd_extra: 0,
                instance: inst,
                icon: 0,
                cursor: 0,
                background: COLOR_WINDOW + 1,
                menu_name: std::ptr::null(),
                class_name: class.as_ptr(),
                icon_sm: 0,
            };
            RegisterClassExW(&wc);
            let h = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                960,
                540,
                0,
                0,
                inst,
                0,
            );
            // SW_SHOWNOACTIVATE: no le quita el foco a quien lanza la prueba.
            ShowWindow(h, 4);
            if multi {
                let panel = wide("NOVA TestGame · panel");
                let tool = wide("NOVA TestGame · herramienta");
                let dialog = wide("NOVA TestGame · diálogo");
                let p = CreateWindowExW(0, class.as_ptr(), panel.as_ptr(), WS_OVERLAPPEDWINDOW, 80, 80, 480, 320, 0, 0, inst, 0);
                let t = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    tool.as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    120,
                    120,
                    300,
                    120,
                    0,
                    0,
                    inst,
                    0,
                );
                // Con dueño (la principal): Windows lo oculta y lo muestra con su dueño.
                let d = CreateWindowExW(0, class.as_ptr(), dialog.as_ptr(), WS_POPUP_CAPTION, 160, 160, 320, 160, h, 0, inst, 0);
                for w in [p, t, d] {
                    ShowWindow(w, 4);
                }
            }
            let mut m: Msg = std::mem::zeroed();
            while GetMessageW(&mut m, 0, 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

#[cfg(not(any(windows, nova_check_windows)))]
mod window {
    pub fn run(_title: &str, _multi: bool) {
        // Sin ventanas en esta plataforma: solo latidos.
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }
}
