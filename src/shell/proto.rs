//! Messages echanges avec les processus enfants : une ligne JSON, suivie
//! pour les reponses de `len` octets RGBA.
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read, Write};

/// Garde-fou : une image de 1024 px de cote fait 4 Mo.
pub const MAX_PAYLOAD: usize = 64 * 1024 * 1024;
/// Un processus compromis ne doit pas pouvoir remplir la memoire.
const MAX_LINE: u64 = 16 * 1024 * 1024;
/// Un chemin Windows fait au plus 32 767 caracteres.
const MAX_TEXT: usize = 100_000;
const MAX_ITEMS: usize = 5000;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum Req {
    /// Icone (sans apercu du contenu), avec nom affiche et libelle du type.
    Icon { path: String, size: u32, dir: bool },
    /// Icone d'un type de fichier : aucun fichier n'est ouvert.
    Ext { ext: String, size: u32 },
    /// Miniature du contenu.
    Thumb { path: String, size: u32, cache_only: bool },
    /// Contenu d'un dossier virtuel du Shell (Acces rapide, Reseau...).
    Enum { path: String },
    /// Tests de robustesse.
    Crash,
    Hang,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ShellItem {
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Reply {
    pub ok: bool,
    #[serde(default)]
    pub w: u32,
    #[serde(default)]
    pub h: u32,
    #[serde(default)]
    pub len: usize,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub type_name: Option<String>,
    #[serde(default)]
    pub items: Vec<ShellItem>,
}

pub fn write_reply(out: &mut impl Write, mut r: Reply, data: &[u8]) -> io::Result<()> {
    r.len = data.len();
    let mut line = serde_json::to_vec(&r)?;
    line.push(b'\n');
    out.write_all(&line)?;
    out.write_all(data)?;
    out.flush()
}

pub fn read_reply(inp: &mut impl BufRead) -> io::Result<(Reply, Vec<u8>)> {
    let mut line = Vec::new();
    if inp.take(MAX_LINE).read_until(b'\n', &mut line)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let mut r: Reply = serde_json::from_slice(&line)?;
    // Un processus compromis ne dicte pas des noms demesures a l'affichage.
    let short = |s: &String| s.len() <= MAX_TEXT;
    r.display = r.display.filter(short);
    r.type_name = r.type_name.filter(short);
    r.items.retain(|i| short(&i.name) && short(&i.path));
    r.items.truncate(MAX_ITEMS);
    let expected = (r.w as usize).checked_mul(r.h as usize).and_then(|n| n.checked_mul(4));
    if r.len > MAX_PAYLOAD || expected != Some(r.len) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "taille d'image incoherente"));
    }
    let mut data = vec![0; r.len];
    inp.read_exact(&mut data)?;
    Ok((r, data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let mut buf = Vec::new();
        let r = Reply { ok: true, w: 2, h: 1, display: Some("é\n".into()), ..Default::default() };
        write_reply(&mut buf, r, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        let (r, d) = read_reply(&mut &buf[..]).unwrap();
        assert_eq!((r.w, r.display.as_deref(), d.len()), (2, Some("é\n"), 8));
    }
    #[test]
    fn rejects_garbage() {
        assert!(read_reply(&mut &b"pas du json\n"[..]).is_err());
        assert!(read_reply(&mut &b"{\"ok\":true,\"w\":9,\"h\":9,\"len\":4}\nabcd"[..]).is_err());
        assert!(read_reply(&mut &b""[..]).is_err());
    }
}
