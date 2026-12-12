//! Almacenamiento local de NOVA.
//!
//! Estructura (por defecto `%LOCALAPPDATA%\NOVA`, sobrescribible con `NOVA_DATA_DIR`):
//! ```text
//! NOVA/
//!   nova.db
//!   artwork/<game_id>/cover.<ext>
//!   logs/
//!   checkpoints/        (QR-E, Fase 5)
//! ```

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("no se pudo determinar la carpeta de datos del usuario")]
    NoDataDir,
    #[error("el archivo no existe: {0}")]
    NotFound(String),
    #[error("el archivo no es una imagen PNG, JPEG o WebP")]
    NotAnImage,
    #[error("la imagen supera el máximo de {max_mb} MB")]
    TooLarge { max_mb: u64 },
    #[error("error de E/S: {0}")]
    Io(#[from] std::io::Error),
}

const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct DataDirs {
    pub root: PathBuf,
}

impl DataDirs {
    /// Resuelve la carpeta de datos y crea la estructura si no existe.
    pub fn resolve() -> Result<Self, StorageError> {
        let root = match std::env::var_os("NOVA_DATA_DIR") {
            Some(p) => PathBuf::from(p),
            None => dirs::data_local_dir().ok_or(StorageError::NoDataDir)?.join("NOVA"),
        };
        Self::at(root)
    }

    pub fn at(root: PathBuf) -> Result<Self, StorageError> {
        let d = Self { root };
        for p in [d.root.clone(), d.artwork_dir(), d.logs_dir(), d.checkpoints_dir()] {
            fs::create_dir_all(p)?;
        }
        Ok(d)
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("nova.db")
    }
    pub fn artwork_dir(&self) -> PathBuf {
        self.root.join("artwork")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn checkpoints_dir(&self) -> PathBuf {
        self.root.join("checkpoints")
    }

    /// Copia una imagen elegida por el usuario a `artwork/<game_id>/<kind>.<ext>`.
    /// Valida el tipo real por su firma (no por la extensión) y el tamaño.
    pub fn import_artwork(&self, game_id: &str, kind: &str, src: &Path) -> Result<PathBuf, StorageError> {
        let meta = fs::metadata(src).map_err(|_| StorageError::NotFound(src.display().to_string()))?;
        if !meta.is_file() {
            return Err(StorageError::NotFound(src.display().to_string()));
        }
        if meta.len() > MAX_IMAGE_BYTES {
            return Err(StorageError::TooLarge { max_mb: MAX_IMAGE_BYTES / 1024 / 1024 });
        }
        let ext = sniff_image(src)?;
        let dir = self.artwork_dir().join(sanitize(game_id));
        fs::create_dir_all(&dir)?;
        // Elimina versiones anteriores con otra extensión.
        for old in ["png", "jpg", "webp"] {
            let p = dir.join(format!("{kind}.{old}"));
            if p.exists() {
                fs::remove_file(p)?;
            }
        }
        let dst = dir.join(format!("{}.{ext}", sanitize(kind)));
        fs::copy(src, &dst)?;
        Ok(dst)
    }

    /// Borra el arte importado de un juego (al eliminar un juego personalizado).
    pub fn remove_artwork(&self, game_id: &str) -> Result<(), StorageError> {
        let dir = self.artwork_dir().join(sanitize(game_id));
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    /// ¿La ruta pertenece a la carpeta de arte gestionada por NOVA?
    pub fn is_managed_artwork(&self, p: &Path) -> bool {
        p.starts_with(self.artwork_dir())
    }
}

fn sanitize(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect()
}

/// Devuelve la extensión real de una imagen según su firma.
pub fn sniff_image(p: &Path) -> Result<&'static str, StorageError> {
    let mut head = [0u8; 12];
    let mut f = fs::File::open(p)?;
    let n = f.read(&mut head)?;
    let h = &head[..n];
    if h.starts_with(&[0x89, b'P', b'N', b'G']) {
        Ok("png")
    } else if h.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Ok("jpg")
    } else if n >= 12 && &h[0..4] == b"RIFF" && &h[8..12] == b"WEBP" {
        Ok("webp")
    } else {
        Err(StorageError::NotAnImage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_png_by_signature_and_rejects_fakes() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = DataDirs::at(tmp.path().join("NOVA")).unwrap();
        let png = tmp.path().join("cover.jpg"); // extensión engañosa: es PNG
        fs::write(&png, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
        let out = dirs.import_artwork("abc-123", "cover", &png).unwrap();
        assert!(out.ends_with("abc-123/cover.png"));
        assert!(dirs.is_managed_artwork(&out));

        let fake = tmp.path().join("x.png");
        fs::write(&fake, b"not an image").unwrap();
        assert!(matches!(dirs.import_artwork("g", "cover", &fake), Err(StorageError::NotAnImage)));

        dirs.remove_artwork("abc-123").unwrap();
        assert!(!out.exists());
    }

    #[test]
    fn sanitizes_ids() {
        assert_eq!(sanitize("../../etc"), "etc");
    }
}
