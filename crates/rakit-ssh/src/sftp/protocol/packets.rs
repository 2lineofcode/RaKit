//! Ported from RaKit src-tauri/src/ssh/sftp/protocol/packets.rs at 3cab6227.
use super::Entry;

pub(super) fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_be_bytes());
}

pub(super) fn string(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 4);
    put32(&mut out, bytes.len() as u32);
    out.extend(bytes);
    out
}

pub(super) struct Reader<'a>(pub(super) &'a [u8]);

impl<'a> Reader<'a> {
    pub(super) fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.0.len() {
            return Err("Invalid SFTP response.".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    pub(super) fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    pub(super) fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub(super) fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub(super) fn string(&mut self) -> Result<&'a [u8], String> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

pub(super) fn status(data: &[u8], expected: u32) -> Result<(), String> {
    let mut r = Reader(data);
    if r.byte()? != 101 {
        return Err("Invalid SFTP response.".into());
    }
    r.u32()?;
    let code = r.u32()?;
    if code == expected {
        return Ok(());
    }
    Err(match code {
        2 => "File or folder not found.",
        3 => "Permission denied.",
        8 => "SFTP operation is unsupported.",
        _ => "SFTP operation failed.",
    }
    .into())
}

pub(super) fn response(data: &[u8], kind: u8) -> Result<Reader<'_>, String> {
    if data.first() == Some(&101) {
        status(data, 0)?;
        return Err("Invalid SFTP response.".into());
    }
    let mut r = Reader(data);
    if r.byte()? != kind {
        return Err("Invalid SFTP response.".into());
    }
    r.u32()?;
    Ok(r)
}

pub(super) fn attrs(r: &mut Reader<'_>) -> Result<Entry, String> {
    let flags = r.u32()?;
    if flags & !0x8000000f != 0 {
        return Err("Invalid SFTP response.".into());
    }
    let size = if flags & 1 != 0 { Some(r.u64()?) } else { None };
    if flags & 2 != 0 {
        r.u32()?;
        r.u32()?;
    }
    let mode = if flags & 4 != 0 { r.u32()? } else { 0 };
    let modified = if flags & 8 != 0 {
        r.u32()?;
        Some(r.u32()? as u64)
    } else {
        None
    };
    if flags & 0x80000000 != 0 {
        let count = r.u32()?;
        if count > 256 {
            return Err("Invalid SFTP response.".into());
        }
        for _ in 0..count {
            r.string()?;
            r.string()?;
        }
    }
    Ok(Entry {
        local_identity: None,
        name: String::new(),
        kind: match mode & 0o170000 {
            0o040000 => "folder",
            0o100000 => "file",
            0o120000 => "link",
            _ => "other",
        }
        .into(),
        size,
        modified,
        mode: format!("{:o}", mode & 0o7777),
    })
}
