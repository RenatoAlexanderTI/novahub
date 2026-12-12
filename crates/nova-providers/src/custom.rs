//! Juegos personalizados: validación segura de lo que el usuario añade a mano.
//!
//! Tipos admitidos: `.exe`, `.lnk`, `.bat`/`.cmd` (con confirmación explícita tras ver el
//! contenido) y URI de protocolos de lanzamiento (los desconocidos requieren confirmación).

use std::fs;
use std::io::Read;
use std::path::Path;

use nova_core::library::{LaunchSpec, LauncherRequirement, SourceKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Protocolos de launchers conocidos: se aceptan sin confirmación extra.
const KNOWN_SCHEMES: &[&str] = &[
    "steam",
    "com.epicgames.launcher",
    "uplay",
    "ubisoft",
    "amazon-games",
    "battlenet",
    "origin",
    "origin2",
    "link2ea",
    "itch",
    "goggalaxy",
    "heroic",
    "riotclient",
];

/// Protocolos que nunca se aceptan (ejecución de código o acceso a archivos por la puerta de atrás).
const BLOCKED_SCHEMES: &[&str] = &[
    "file", "javascript", "data", "vbscript", "ms-msdt", "search-ms", "search", "ms-officecmd",
    "shell", "ms-cxh", "ms-cxh-full",
];

/// Caracteres que `cmd.exe` interpreta; no se aceptan en argumentos de scripts.
const CMD_META: &[char] = &['&', '|', '<', '>', '^', '%', '!', '"', '\n', '\r'];

const MAX_SCRIPT_PREVIEW: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TargetKind {
    Executable,
    Shortcut,
    Script,
    Uri,
    Unsupported,
}

/// Lo que la UI necesita saber antes de guardar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetInfo {
    pub kind: TargetKind,
    pub exists: bool,
    pub suggested_name: Option<String>,
    /// Contenido del script para que el usuario lo revise antes de confirmar.
    pub script_preview: Option<String>,
    pub needs_confirmation: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomGameInput {
    pub name: String,
    pub target: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub source_override: Option<SourceKind>,
    #[serde(default)]
    pub cover_path: Option<String>,
    /// El usuario revisó el script y confirmó ejecutarlo.
    #[serde(default)]
    pub confirm_script: bool,
    /// El usuario confirmó un protocolo desconocido.
    #[serde(default)]
    pub confirm_uri: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidCustomGame {
    pub name: String,
    pub launch: LaunchSpec,
    pub install_path: Option<String>,
    pub needs_launcher: LauncherRequirement,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CustomError {
    #[error("Escribe un nombre para el juego.")]
    EmptyName,
    #[error("Elige un ejecutable, acceso directo, script o protocolo de lanzamiento.")]
    EmptyTarget,
    #[error("No se encontró el archivo: {0}")]
    NotFound(String),
    #[error("El archivo no es un ejecutable de Windows válido.")]
    NotAnExecutable,
    #[error("Tipo de archivo no admitido. Usa .exe, .lnk, .bat, .cmd o un protocolo de lanzamiento.")]
    Unsupported,
    #[error("Revisa y confirma el contenido del script antes de guardarlo.")]
    ScriptNotConfirmed,
    #[error("Los argumentos de un script no pueden contener {0:?}.")]
    UnsafeScriptArg(char),
    #[error("Los argumentos tienen comillas sin cerrar.")]
    UnbalancedQuotes,
    #[error("El protocolo «{0}» no está permitido.")]
    BlockedScheme(String),
    #[error("El protocolo «{0}» no es un launcher conocido. Confírmalo para continuar.")]
    UnknownSchemeNotConfirmed(String),
    #[error("Las URI no admiten argumentos ni directorio de trabajo.")]
    UriWithArgs,
    #[error("El directorio de trabajo no existe: {0}")]
    BadWorkingDir(String),
}

/// Clasifica el destino sin modificar nada.
pub fn inspect(target: &str) -> TargetInfo {
    let target = target.trim();
    if let Some(scheme) = uri_scheme(target) {
        let blocked = BLOCKED_SCHEMES.contains(&scheme.as_str());
        let known = KNOWN_SCHEMES.contains(&scheme.as_str());
        return TargetInfo {
            kind: if blocked { TargetKind::Unsupported } else { TargetKind::Uri },
            exists: true,
            suggested_name: None,
            script_preview: None,
            needs_confirmation: !blocked && !known,
            message: if blocked {
                Some(CustomError::BlockedScheme(scheme).to_string())
            } else if !known {
                Some(format!("«{scheme}» no es un protocolo de launcher conocido."))
            } else {
                None
            },
        };
    }
    let path = Path::new(target);
    let exists = path.is_file();
    let kind = match extension(path).as_deref() {
        Some("exe") => TargetKind::Executable,
        Some("lnk") => TargetKind::Shortcut,
        Some("bat" | "cmd") => TargetKind::Script,
        _ => TargetKind::Unsupported,
    };
    let script_preview = (kind == TargetKind::Script && exists).then(|| read_preview(path));
    TargetInfo {
        kind,
        exists,
        suggested_name: path.file_stem().map(|s| prettify(&s.to_string_lossy())),
        needs_confirmation: kind == TargetKind::Script,
        script_preview,
        message: if !exists {
            Some(CustomError::NotFound(target.to_string()).to_string())
        } else if kind == TargetKind::Unsupported {
            Some(CustomError::Unsupported.to_string())
        } else {
            None
        },
    }
}

pub fn validate(input: &CustomGameInput) -> Result<ValidCustomGame, CustomError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(CustomError::EmptyName);
    }
    let target = input.target.trim();
    if target.is_empty() {
        return Err(CustomError::EmptyTarget);
    }
    let working_dir = input
        .working_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(wd) = &working_dir {
        if !Path::new(wd).is_dir() {
            return Err(CustomError::BadWorkingDir(wd.clone()));
        }
    }

    if let Some(scheme) = uri_scheme(target) {
        if BLOCKED_SCHEMES.contains(&scheme.as_str()) {
            return Err(CustomError::BlockedScheme(scheme));
        }
        if !KNOWN_SCHEMES.contains(&scheme.as_str()) && !input.confirm_uri {
            return Err(CustomError::UnknownSchemeNotConfirmed(scheme));
        }
        if !input.args.trim().is_empty() || working_dir.is_some() {
            return Err(CustomError::UriWithArgs);
        }
        return Ok(ValidCustomGame {
            name: name.to_string(),
            launch: LaunchSpec::Uri { uri: target.to_string() },
            install_path: None,
            needs_launcher: if KNOWN_SCHEMES.contains(&scheme.as_str()) {
                LauncherRequirement::Required
            } else {
                LauncherRequirement::Unknown
            },
        });
    }

    let path = Path::new(target);
    if !path.is_file() {
        return Err(CustomError::NotFound(target.to_string()));
    }
    let args = parse_args(&input.args)?;
    let parent = path.parent().map(|p| p.display().to_string());
    let launch = match extension(path).as_deref() {
        Some("exe") => {
            if !has_mz_header(path) {
                return Err(CustomError::NotAnExecutable);
            }
            LaunchSpec::Executable { path: target.to_string(), args, working_dir }
        }
        Some("bat" | "cmd") => {
            if !input.confirm_script {
                return Err(CustomError::ScriptNotConfirmed);
            }
            if let Some(c) = args.iter().flat_map(|a| a.chars()).find(|c| CMD_META.contains(c)) {
                return Err(CustomError::UnsafeScriptArg(c));
            }
            LaunchSpec::Script { path: target.to_string(), args, working_dir }
        }
        Some("lnk") => {
            if !args.is_empty() || working_dir.is_some() {
                // Un .lnk lleva sus propios argumentos y carpeta.
                return Err(CustomError::UriWithArgs);
            }
            LaunchSpec::Shortcut { path: target.to_string() }
        }
        _ => return Err(CustomError::Unsupported),
    };
    Ok(ValidCustomGame {
        name: name.to_string(),
        launch,
        install_path: parent,
        needs_launcher: LauncherRequirement::NotRequired,
    })
}

/// Divide argumentos con reglas al estilo de Windows: espacios separan, comillas dobles agrupan,
/// `\"` es una comilla literal.
pub fn parse_args(text: &str) -> Result<Vec<String>, CustomError> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                chars.next();
                cur.push('"');
                has_token = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if in_quotes {
        return Err(CustomError::UnbalancedQuotes);
    }
    if has_token {
        out.push(cur);
    }
    Ok(out)
}

/// Devuelve el esquema si `s` es una URI (excluye rutas `C:\…`).
fn uri_scheme(s: &str) -> Option<String> {
    let (scheme, rest) = s.split_once(':')?;
    if scheme.len() < 2 || rest.is_empty() {
        return None;
    }
    let mut chars = scheme.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest_ok = chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (first_ok && rest_ok).then(|| scheme.to_ascii_lowercase())
}

fn extension(p: &Path) -> Option<String> {
    p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase)
}

fn has_mz_header(p: &Path) -> bool {
    let mut b = [0u8; 2];
    fs::File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"MZ"
}

fn read_preview(p: &Path) -> String {
    let mut buf = Vec::new();
    let _ = fs::File::open(p).and_then(|f| f.take(MAX_SCRIPT_PREVIEW as u64).read_to_end(&mut buf));
    String::from_utf8_lossy(&buf).into_owned()
}

/// `my_game-launcher` → `My Game Launcher`.
fn prettify(stem: &str) -> String {
    stem.split(['_', '-', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(dir: &Path, name: &str) -> String {
        let p = dir.join(name);
        fs::write(&p, b"MZ\x90\x00").unwrap();
        p.display().to_string()
    }

    fn input(name: &str, target: &str) -> CustomGameInput {
        CustomGameInput { name: name.into(), target: target.into(), ..Default::default() }
    }

    #[test]
    fn executable_with_quoted_args() {
        let t = tempfile::tempdir().unwrap();
        let path = exe(t.path(), "game.exe");
        let mut i = input("Mi juego", &path);
        i.args = r#"-windowed --profile "Jugador 1""#.into();
        let v = validate(&i).unwrap();
        assert_eq!(
            v.launch,
            LaunchSpec::Executable {
                path,
                args: vec!["-windowed".into(), "--profile".into(), "Jugador 1".into()],
                working_dir: None
            }
        );
        assert_eq!(v.needs_launcher, LauncherRequirement::NotRequired);
    }

    #[test]
    fn fake_exe_is_rejected() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("fake.exe");
        fs::write(&p, b"hello").unwrap();
        assert_eq!(validate(&input("x", &p.display().to_string())), Err(CustomError::NotAnExecutable));
    }

    #[test]
    fn scripts_require_confirmation_and_safe_args() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("run.bat");
        fs::write(&p, "@echo off\nstart game.exe\n").unwrap();
        let target = p.display().to_string();

        let info = inspect(&target);
        assert_eq!(info.kind, TargetKind::Script);
        assert!(info.needs_confirmation);
        assert!(info.script_preview.unwrap().contains("start game.exe"));

        assert_eq!(validate(&input("x", &target)), Err(CustomError::ScriptNotConfirmed));
        let mut i = input("x", &target);
        i.confirm_script = true;
        i.args = "a&calc".into();
        assert_eq!(validate(&i), Err(CustomError::UnsafeScriptArg('&')));
        i.args = "--fast".into();
        assert!(matches!(validate(&i).unwrap().launch, LaunchSpec::Script { .. }));
    }

    #[test]
    fn uri_rules() {
        assert!(matches!(
            validate(&input("Steam", "steam://rungameid/10")).unwrap().launch,
            LaunchSpec::Uri { .. }
        ));
        assert_eq!(
            validate(&input("x", "file:///C:/Windows/System32/calc.exe")),
            Err(CustomError::BlockedScheme("file".into()))
        );
        assert_eq!(
            validate(&input("x", "myemu://start")),
            Err(CustomError::UnknownSchemeNotConfirmed("myemu".into()))
        );
        let mut i = input("x", "myemu://start");
        i.confirm_uri = true;
        assert!(validate(&i).is_ok());
        assert!(inspect("myemu://start").needs_confirmation);
    }

    #[test]
    fn windows_drive_paths_are_not_uris() {
        assert_eq!(uri_scheme(r"C:\Games\x.exe"), None);
        assert_eq!(uri_scheme("steam://run/1").as_deref(), Some("steam"));
    }

    #[test]
    fn args_parser() {
        assert_eq!(parse_args("").unwrap(), Vec::<String>::new());
        assert_eq!(parse_args(r#"a "b c" "" \"d"#).unwrap(), vec!["a", "b c", "", "\"d"]);
        assert_eq!(parse_args(r#""open"#), Err(CustomError::UnbalancedQuotes));
    }

    #[test]
    fn empty_and_missing() {
        assert_eq!(validate(&input(" ", "x")), Err(CustomError::EmptyName));
        assert_eq!(validate(&input("a", "")), Err(CustomError::EmptyTarget));
        assert!(matches!(validate(&input("a", "/nope/game.exe")), Err(CustomError::NotFound(_))));
        assert_eq!(prettify("my_cool-game"), "My Cool Game");
    }
}
