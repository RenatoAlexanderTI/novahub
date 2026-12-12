// Oculta la consola en Windows en compilaciones de release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    nova_ui_lib::run()
}
