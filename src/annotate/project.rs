//! The `.glint` project file: the editable document and its images in one file.
//! Layout: 8 byte signature, then blocks with a 32-bit length. The first block is the
//! document as JSON, the second is the base image as PNG, the others are pictures.

use super::doc::{Doc, State};
use crate::files;
use std::path::Path;

const MAGIC: &[u8; 8] = b"GLINT\x01\r\n";

pub fn save(st: &State, path: &Path) -> Result<(), String> {
    let mut out = MAGIC.to_vec();
    let mut block = |b: &[u8]| {
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b);
    };
    block(&serde_json::to_vec(&st.doc).map_err(|e| e.to_string())?);
    block(&files::encode_png(&st.base)?);
    for p in &st.pics {
        block(&files::encode_png(p)?);
    }
    let tmp = path.with_extension("glint-tmp");
    std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

pub fn load(path: &Path) -> Result<State, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let mut rest = data.strip_prefix(MAGIC.as_slice()).ok_or("The file is not a Glint project.")?;
    let mut blocks = vec![];
    while rest.len() >= 4 {
        let n = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        let b = rest.get(4..4 + n).ok_or("The file is not complete.")?;
        blocks.push(b);
        rest = &rest[4 + n..];
    }
    if blocks.len() < 2 {
        return Err("The file is not complete.".into());
    }
    let doc: Doc = serde_json::from_slice(blocks[0]).map_err(|e| e.to_string())?;
    let base = files::decode(blocks[1])?;
    let pics = blocks[2..].iter().map(|b| files::decode(b)).collect::<Result<_, _>>()?;
    Ok(State { doc, base, pics })
}
