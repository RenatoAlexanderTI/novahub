//! Parser del formato de texto KeyValues de Valve (`.vdf`, `.acf`).
//!
//! Gramática soportada: cadenas entre comillas (con escapes `\" \\ \n \t`), cadenas sin comillas,
//! bloques `{ }`, comentarios `//` y condicionales `[$WIN32]` (se ignoran).

use thiserror::Error;

#[derive(Debug, Clone, PartialEq)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// Busca una clave (sin distinguir mayúsculas) en un objeto.
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(entries) => entries
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    /// Recorre una ruta de claves: `root.path(&["AppState", "name"])`.
    pub fn path(&self, keys: &[&str]) -> Option<&Vdf> {
        keys.iter().try_fold(self, |node, k| node.get(k))
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }

    pub fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Obj(e) => e,
            Vdf::Str(_) => &[],
        }
    }

    pub fn str_at(&self, keys: &[&str]) -> Option<&str> {
        self.path(keys).and_then(Vdf::as_str)
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum VdfError {
    #[error("fin de archivo inesperado en la línea {0}")]
    UnexpectedEof(usize),
    #[error("'}}' sin bloque abierto en la línea {0}")]
    UnbalancedClose(usize),
    #[error("se esperaba una clave en la línea {0}")]
    ExpectedKey(usize),
}

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Open,
    Close,
}

struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        Self { chars: src.chars().peekable(), line: 1 }
    }

    fn next_tok(&mut self) -> Result<Option<Tok>, VdfError> {
        loop {
            let Some(&c) = self.chars.peek() else { return Ok(None) };
            match c {
                '\n' => {
                    self.line += 1;
                    self.chars.next();
                }
                c if c.is_whitespace() => {
                    self.chars.next();
                }
                '/' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'/') {
                        for c in self.chars.by_ref() {
                            if c == '\n' {
                                self.line += 1;
                                break;
                            }
                        }
                    } else {
                        return Ok(Some(Tok::Str(self.bare(String::from("/")))));
                    }
                }
                '[' => {
                    // Condicional de plataforma: `[$WIN32]`. Se descarta.
                    for c in self.chars.by_ref() {
                        if c == ']' {
                            break;
                        }
                    }
                }
                '{' => {
                    self.chars.next();
                    return Ok(Some(Tok::Open));
                }
                '}' => {
                    self.chars.next();
                    return Ok(Some(Tok::Close));
                }
                '"' => {
                    self.chars.next();
                    return self.quoted().map(|s| Some(Tok::Str(s)));
                }
                _ => return Ok(Some(Tok::Str(self.bare(String::new())))),
            }
        }
    }

    fn quoted(&mut self) -> Result<String, VdfError> {
        let mut out = String::new();
        while let Some(c) = self.chars.next() {
            match c {
                '"' => return Ok(out),
                '\\' => match self.chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => return Err(VdfError::UnexpectedEof(self.line)),
                },
                '\n' => {
                    self.line += 1;
                    out.push('\n');
                }
                c => out.push(c),
            }
        }
        Err(VdfError::UnexpectedEof(self.line))
    }

    fn bare(&mut self, mut out: String) -> String {
        while let Some(&c) = self.chars.peek() {
            if c.is_whitespace() || c == '{' || c == '}' || c == '"' {
                break;
            }
            out.push(c);
            self.chars.next();
        }
        out
    }
}

/// Analiza un documento completo. El resultado es siempre un objeto raíz.
pub fn parse(src: &str) -> Result<Vdf, VdfError> {
    let mut lx = Lexer::new(src);
    let entries = parse_entries(&mut lx, true)?;
    Ok(Vdf::Obj(entries))
}

fn parse_entries(lx: &mut Lexer<'_>, root: bool) -> Result<Vec<(String, Vdf)>, VdfError> {
    let mut entries = Vec::new();
    loop {
        let key = match lx.next_tok()? {
            None if root => return Ok(entries),
            None => return Err(VdfError::UnexpectedEof(lx.line)),
            Some(Tok::Close) if !root => return Ok(entries),
            Some(Tok::Close) => return Err(VdfError::UnbalancedClose(lx.line)),
            Some(Tok::Open) => return Err(VdfError::ExpectedKey(lx.line)),
            Some(Tok::Str(s)) => s,
        };
        let value = match lx.next_tok()? {
            None => return Err(VdfError::UnexpectedEof(lx.line)),
            Some(Tok::Open) => Vdf::Obj(parse_entries(lx, false)?),
            Some(Tok::Str(s)) => Vdf::Str(s),
            Some(Tok::Close) => return Err(VdfError::ExpectedKey(lx.line)),
        };
        entries.push((key, value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders() {
        let src = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps"
		{
			"228980"		"171009078"
			"1091500"		"70000000000"
		}
	}
	"1"
	{
		"path"		"D:\\SteamLibrary"
	}
}
"#;
        let v = parse(src).unwrap();
        let lf = v.get("LibraryFolders").unwrap();
        assert_eq!(lf.entries().len(), 2);
        assert_eq!(lf.str_at(&["0", "path"]), Some(r"C:\Program Files (x86)\Steam"));
        assert_eq!(lf.str_at(&["1", "path"]), Some(r"D:\SteamLibrary"));
        assert_eq!(lf.path(&["0", "apps"]).unwrap().entries().len(), 2);
    }

    #[test]
    fn handles_comments_conditionals_and_bom() {
        let src = "\u{feff}// comentario\n\"a\" { \"b\" \"1\" [$WIN32] \"c\" bare }";
        let v = parse(src).unwrap();
        assert_eq!(v.str_at(&["a", "b"]), Some("1"));
        assert_eq!(v.str_at(&["a", "c"]), Some("bare"));
    }

    #[test]
    fn escapes() {
        let v = parse(r#""k" "say \"hi\"\\n""#).unwrap();
        assert_eq!(v.str_at(&["k"]), Some("say \"hi\"\\n"));
    }

    #[test]
    fn rejects_truncated_input() {
        assert!(parse(r#""a" { "b" "1""#).is_err());
        assert!(parse(r#""a" "unterminated"#).is_err());
        assert_eq!(parse("}"), Err(VdfError::UnbalancedClose(1)));
    }
}
