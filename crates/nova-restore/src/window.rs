//! Elección de la ventana principal de un juego y comprobación del primer plano.
//!
//! Reglas puras (sin llamadas al sistema) para poder probarlas con casos difíciles: varios
//! procesos, ventanas auxiliares, la ventana minimizada, oculta tras el «fantasma» de Windows o
//! destruida y vuelta a crear, y HWND reutilizados por otro programa.

use crate::platform::{WindowInfo, WindowRef};

/// Elige la ventana principal entre las candidatas, que ya son ventanas sin dueño de los
/// procesos de la sesión (dueño verificado por el llamador).
///
/// `main`: PID del ejecutable principal del juego (la raíz del árbol). `None` si no se conoce.
///
/// 1. Si la ventana recordada al suspender (`hint`) sigue existiendo **y** pertenece a uno de esos
///    procesos, se usa aunque esté oculta: tras una congelación larga Windows la oculta hasta que
///    el juego vuelve a atender mensajes.
/// 2. Si no, se descartan las ventanas de herramientas y las de tamaño 0 sin título (ventanas
///    auxiliares invisibles de los motores).
/// 3. Una ventana que no se puede mostrar (oculta o camuflada) solo es candidata si es del
///    ejecutable principal. Las ventanas ocultas de los procesos auxiliares (p. ej. la ventana de
///    mensajes de `crs-handler.exe`, el gestor de fallos de Spider-Man) **nunca** se eligen ni se
///    restauran: no son la ventana del juego y mostrarlas sería tocar un proceso ajeno al juego.
/// 4. Gana la que se puede mostrar (visible o minimizada, no camuflada) y, entre ellas, la de
///    mayor área (como hasta ahora); a igualdad de área, la del ejecutable principal y después la
///    que tiene título. Las ventanas visibles de un proceso hijo siguen siendo válidas: hay juegos
///    que dibujan en un proceso hijo (Sifu).
///
/// Nunca devuelve una ventana de otro proceso: solo elige entre `cands`.
pub fn pick_main_window(cands: &[WindowInfo], pids: &[u32], main: Option<u32>, hint: Option<isize>) -> Option<WindowInfo> {
    let ours = |w: &&WindowInfo| pids.contains(&w.pid);
    if let Some(h) = hint {
        if let Some(w) = cands.iter().filter(ours).find(|w| w.hwnd == h && !w.tool) {
            return Some(*w);
        }
    }
    let is_main = |w: &WindowInfo| main.is_some_and(|m| m == w.pid);
    cands
        .iter()
        .filter(ours)
        .filter(|w| !w.tool && (w.area > 0 || w.has_title))
        .filter(|w| showable(w) || is_main(w) || main.is_none())
        .max_by_key(|w| (showable(w), w.area, is_main(w), w.has_title))
        .copied()
}

/// ¿Se le puede devolver el primer plano tal como está (sin esperar a que el juego la muestre)?
pub fn showable(w: &WindowInfo) -> bool {
    (w.visible || w.iconic) && !w.cloaked
}

/// ¿Necesita restaurarse antes de pedir el primer plano?
pub fn needs_restore(w: &WindowInfo) -> bool {
    w.iconic || !w.visible
}

/// ¿El primer plano es del juego? Se acepta cualquier ventana de sus procesos (algunos juegos
/// ponen al frente una ventana distinta de la principal, p. ej. su ventana de render).
pub fn foreground_is_game(fg_pid: Option<u32>, pids: &[u32]) -> bool {
    fg_pid.is_some_and(|p| pids.contains(&p))
}

/// Área mínima de una ventana sin título para considerarla «del juego» al ocultar (las ventanas
/// auxiliares de los motores suelen ser de 0×0 o diminutas).
pub const HIDE_MIN_UNTITLED_AREA: u64 = 160 * 120;

/// Ventanas que hay que ocultar al suspender: las que Windows muestra en Alt+Tab y en la barra
/// de tareas. De `cands` (ventanas **sin dueño** de los procesos del juego) se toman las visibles,
/// no camufladas por DWM y que no son ventanas de herramientas; las auxiliares sin título y
/// diminutas se dejan. Nunca devuelve ventanas de otros procesos. Las ventanas con dueño
/// (diálogos) no se tocan: Windows las oculta y las muestra con su dueño.
pub fn windows_to_hide(cands: &[WindowInfo], pids: &[u32]) -> Vec<WindowInfo> {
    cands
        .iter()
        .filter(|w| pids.contains(&w.pid))
        .filter(|w| w.visible && !w.cloaked && !w.tool)
        .filter(|w| w.has_title || w.area >= HIDE_MIN_UNTITLED_AREA)
        .copied()
        .collect()
}

/// ¿Aparecería en Alt+Tab y en la barra de tareas? (criterio de Windows para ventanas sin dueño:
/// visible, no camuflada y sin `WS_EX_TOOLWINDOW`).
pub fn in_task_switcher(w: &WindowInfo) -> bool {
    w.visible && !w.cloaked && !w.tool
}

/// Cómo se vuelve a mostrar una ventana oculta: `true` = minimizada sin activar. La principal se
/// muestra minimizada y la recuperación de foco existente la restaura (Windows recuerda si estaba
/// maximizada) y la trae al frente; las secundarias vuelven a su estado: normales sin activar, o
/// minimizadas si estaban minimizadas o maximizadas (no existe «maximizar sin activar»).
pub fn show_minimized_on_restore(main: bool, was_iconic: bool, was_maximized: bool) -> bool {
    main || was_iconic || was_maximized
}

/// ¿Se puede restaurar una ventana guardada? Debe seguir existiendo y ser del mismo proceso, y ese
/// proceso debe seguir siendo del juego (`pids` = procesos vivos y verificados de la sesión).
pub fn restorable(saved_pid: u32, now: Option<&WindowInfo>, pids: &[u32]) -> bool {
    now.is_some_and(|w| w.pid == saved_pid) && pids.contains(&saved_pid)
}

/// Bits de estilo que cambian por mostrar/ocultar/minimizar (WS_VISIBLE, WS_MINIMIZE,
/// WS_MAXIMIZE): se ignoran al comprobar que NOVA no alteró los estilos.
pub const STATE_STYLE_BITS: i64 = 0x1000_0000 | 0x2000_0000 | 0x0100_0000;

/// ¿Conserva la ventana sus estilos originales (sin contar los bits de estado)?
pub fn styles_preserved(before: (i64, i64), now: (i64, i64)) -> bool {
    (before.0 & !STATE_STYLE_BITS) == (now.0 & !STATE_STYLE_BITS) && before.1 == now.1
}

/// Ventana elegida como referencia ligera (para la plataforma).
pub fn as_ref(w: &WindowInfo) -> WindowRef {
    WindowRef(w.hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(hwnd: isize, pid: u32, visible: bool, iconic: bool, area: u64) -> WindowInfo {
        WindowInfo { hwnd, pid, visible, iconic, cloaked: false, tool: false, has_title: true, area }
    }

    fn tw(hwnd: isize, pid: u32, visible: bool, tool: bool, title: bool, area: u64) -> WindowInfo {
        WindowInfo { hwnd, pid, visible, iconic: false, cloaked: false, tool, has_title: title, area }
    }

    #[test]
    fn hides_only_the_game_windows_shown_in_alt_tab() {
        let c = [
            tw(1, 10, true, false, true, 1920 * 1080), // principal
            tw(2, 11, true, false, true, 640 * 480),   // secundaria en un proceso hijo
            tw(3, 10, true, true, true, 300 * 80),     // ventana de herramientas: no está en Alt+Tab
            tw(4, 10, false, false, true, 800 * 600),  // ya oculta (mensajes, auxiliar)
            tw(5, 10, true, false, false, 1),          // auxiliar diminuta sin título
            tw(6, 10, true, false, false, 1280 * 720), // render sin título, grande: sí
            tw(7, 99, true, false, true, 3840 * 2160), // Steam/Discord/otro programa: nunca
        ];
        let h: Vec<isize> = windows_to_hide(&c, &[10, 11]).iter().map(|w| w.hwnd).collect();
        assert_eq!(h, vec![1, 2, 6]);
        let mut cloaked = c[0];
        cloaked.cloaked = true;
        assert!(windows_to_hide(&[cloaked], &[10]).is_empty(), "camuflada por DWM: no está en Alt+Tab");
    }

    #[test]
    fn restore_plan_and_identity_checks() {
        // Principal: minimizada sin activar; luego la recuperación de foco la restaura.
        assert!(show_minimized_on_restore(true, false, false));
        assert!(!show_minimized_on_restore(false, false, false), "secundaria normal: vuelve normal");
        assert!(show_minimized_on_restore(false, true, false));
        assert!(show_minimized_on_restore(false, false, true));
        let now = tw(1, 10, false, false, true, 100);
        assert!(restorable(10, Some(&now), &[10]));
        assert!(!restorable(10, None, &[10]), "el HWND ya no existe");
        assert!(!restorable(10, Some(&tw(1, 77, false, false, true, 100)), &[10]), "HWND reutilizado por otro proceso");
        assert!(!restorable(10, Some(&now), &[11]), "el proceso ya no es del juego");
        assert!(styles_preserved((0x16CF_0000, 0x100), (0x06CF_0000 | 0x2000_0000, 0x100)), "solo cambian los bits de estado");
        assert!(!styles_preserved((0x16CF_0000, 0x100), (0x16CF_0000, 0x180)), "WS_EX_TOOLWINDOW añadido: alterado");
    }

    #[test]
    fn prefers_the_big_visible_window_of_the_game() {
        let c = [
            w(1, 10, true, false, 300 * 200),   // lanzador/aviso pequeño
            w(2, 11, true, false, 1920 * 1080), // ventana de render en un proceso hijo
            w(3, 99, true, false, 3840 * 2160), // otro programa: nunca
        ];
        assert_eq!(pick_main_window(&c, &[10, 11], Some(10), None).unwrap().hwnd, 2);
    }

    #[test]
    fn minimized_window_is_chosen_and_must_be_restored() {
        let c = [w(5, 10, true, true, 1280 * 720), w(6, 10, false, false, 0)];
        let m = pick_main_window(&c, &[10], Some(10), None).unwrap();
        assert_eq!(m.hwnd, 5);
        assert!(needs_restore(&m));
    }

    #[test]
    fn remembered_window_wins_even_while_hidden_by_the_ghost() {
        // Tras una congelación larga la ventana real está oculta; la auxiliar es más grande.
        let c = [w(7, 10, false, false, 1920 * 1080), w(8, 10, true, false, 2560 * 1440)];
        assert_eq!(pick_main_window(&c, &[10], Some(10), Some(7)).unwrap().hwnd, 7);
        // Sin pista: gana la que se puede mostrar.
        assert_eq!(pick_main_window(&c, &[10], Some(10), None).unwrap().hwnd, 8);
    }

    #[test]
    fn recycled_hwnd_from_another_process_is_ignored() {
        // El juego destruyó su ventana y el número de HWND lo reutiliza otro programa.
        let c = [w(7, 55, true, false, 1920 * 1080), w(9, 10, true, false, 1280 * 720)];
        assert_eq!(pick_main_window(&c, &[10], Some(10), Some(7)).unwrap().hwnd, 9, "ventana recreada del juego");
    }

    #[test]
    fn tool_and_invisible_helper_windows_are_never_main() {
        let mut tool = w(1, 10, true, false, 1920 * 1080);
        tool.tool = true;
        let mut helper = w(2, 10, false, false, 0);
        helper.has_title = false;
        assert_eq!(pick_main_window(&[tool, helper], &[10], Some(10), None), None);
        assert_eq!(pick_main_window(&[tool], &[10], Some(10), Some(1)), None, "ni siquiera recordada");
    }

    #[test]
    fn cloaked_windows_lose_to_showable_ones() {
        let mut cloaked = w(1, 10, true, false, 1920 * 1080);
        cloaked.cloaked = true;
        let shown = w(2, 10, true, false, 800 * 600);
        assert_eq!(pick_main_window(&[cloaked, shown], &[10], Some(10), None).unwrap().hwnd, 2);
    }

    #[test]
    fn hidden_windows_of_auxiliary_processes_are_never_main() {
        // Spider-Man: MilesMorales.exe (10, raíz) aún sin ventana; crs-handler.exe (11) tiene una
        // ventana oculta grande con título.
        let crs = w(5, 11, false, false, 1920 * 1080);
        assert_eq!(pick_main_window(&[crs], &[10, 11], Some(10), None), None, "se espera a la del juego");
        // Cuando aparece la del juego, gana aunque sea más pequeña.
        let game = w(6, 10, true, false, 1280 * 720);
        assert_eq!(pick_main_window(&[crs, game], &[10, 11], Some(10), None).unwrap().hwnd, 6);
        // Oculta, pero del ejecutable principal: sí es candidata (la restaura la reanudación).
        let game_hidden = w(6, 10, false, false, 1280 * 720);
        assert_eq!(pick_main_window(&[crs, game_hidden], &[10, 11], Some(10), None).unwrap().hwnd, 6);
        // Camuflada en un auxiliar tampoco.
        let mut cl = w(7, 11, true, false, 1920 * 1080);
        cl.cloaked = true;
        assert_eq!(pick_main_window(&[cl], &[10, 11], Some(10), None), None);
    }

    #[test]
    fn visible_windows_of_a_child_process_still_work() {
        // Sifu: la raíz (10) no tiene ventana; el proceso hijo (11) dibuja el juego.
        let render = w(8, 11, true, false, 1920 * 1080);
        assert_eq!(pick_main_window(&[render], &[10, 11], Some(10), None).unwrap().hwnd, 8);
        // Minimizada también (se puede mostrar).
        let min = w(8, 11, true, true, 1920 * 1080);
        assert_eq!(pick_main_window(&[min], &[10, 11], Some(10), None).unwrap().hwnd, 8);
        // Oculta por NOVA al suspender: es la recordada.
        let hidden = w(8, 11, false, false, 1920 * 1080);
        assert_eq!(pick_main_window(&[hidden], &[10, 11], Some(10), Some(8)).unwrap().hwnd, 8);
    }

    #[test]
    fn main_executable_wins_ties_over_auxiliaries() {
        let aux = w(1, 11, true, false, 1920 * 1080);
        let main = w(2, 10, true, false, 1920 * 1080);
        assert_eq!(pick_main_window(&[aux, main], &[10, 11], Some(10), None).unwrap().hwnd, 2);
    }

    #[test]
    fn foreground_check_uses_the_session_processes() {
        assert!(foreground_is_game(Some(11), &[10, 11]));
        assert!(!foreground_is_game(Some(12), &[10, 11]));
        assert!(!foreground_is_game(None, &[10]));
    }
}
