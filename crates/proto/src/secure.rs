use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce, Tag};
use serde::{de::DeserializeOwned, Serialize};
use std::io::{self, Read, Write};

const MAX_RECORD: usize = 32 * 1024 * 1024;
const TAG: usize = 16;
const JSON: u8 = 0;
const DATA: u8 = 1;

#[derive(Debug)]
pub enum Record {
    Json(Vec<u8>),
    Data(Vec<u8>),
}

impl Record {
    pub fn parse<T: DeserializeOwned>(&self) -> io::Result<T> {
        match self {
            Record::Json(b) => serde_json::from_slice(b).map_err(invalid),
            Record::Data(_) => Err(invalid("expected a message, got data")),
        }
    }
}

fn invalid<E: std::fmt::Display>(e: E) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn nonce(counter: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_le_bytes());
    n.into()
}

pub struct SecureWriter<W> {
    inner: W,
    cipher: ChaCha20Poly1305,
    counter: u64,
    buf: Vec<u8>,
}

impl<W: Write> SecureWriter<W> {
    pub fn new(inner: W, key: &[u8; 32]) -> Self {
        Self { inner, cipher: ChaCha20Poly1305::new(key.into()), counter: 0, buf: Vec::new() }
    }

    fn put(&mut self, kind: u8, payload: &[u8]) -> io::Result<()> {
        let body = payload.len() + 1;
        if body + TAG > MAX_RECORD {
            return Err(invalid("message too large"));
        }
        let header = ((body + TAG) as u32).to_be_bytes();
        self.buf.clear();
        self.buf.extend_from_slice(&header);
        self.buf.push(kind);
        self.buf.extend_from_slice(payload);
        let tag = self
            .cipher
            .encrypt_in_place_detached(&nonce(self.counter), &header, &mut self.buf[4..])
            .map_err(invalid)?;
        self.counter += 1;
        self.buf.extend_from_slice(&tag);
        self.inner.write_all(&self.buf)?;
        self.inner.flush()
    }

    pub fn data(&mut self, payload: &[u8]) -> io::Result<()> {
        self.put(DATA, payload)
    }

    pub fn json<T: Serialize>(&mut self, msg: &T) -> io::Result<()> {
        self.put(JSON, &serde_json::to_vec(msg).map_err(invalid)?)
    }

    pub fn record(&mut self, r: &Record) -> io::Result<()> {
        match r {
            Record::Json(b) => self.put(JSON, b),
            Record::Data(b) => self.put(DATA, b),
        }
    }

    pub fn get_ref(&self) -> &W {
        &self.inner
    }
}

pub struct SecureReader<R> {
    inner: R,
    cipher: ChaCha20Poly1305,
    counter: u64,
}

impl<R: Read> SecureReader<R> {
    pub fn new(inner: R, key: &[u8; 32]) -> Self {
        Self { inner, cipher: ChaCha20Poly1305::new(key.into()), counter: 0 }
    }

    pub fn next(&mut self) -> io::Result<Record> {
        let mut header = [0u8; 4];
        self.inner.read_exact(&mut header)?;
        let len = u32::from_be_bytes(header) as usize;
        if len <= TAG || len > MAX_RECORD {
            return Err(invalid("bad record length"));
        }
        // Grow with what actually arrives, so a forged length cannot reserve memory.
        let mut buf = Vec::with_capacity(len.min(crate::CHUNK + 64));
        if (&mut self.inner).take(len as u64).read_to_end(&mut buf)? != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let tag = Tag::clone_from_slice(&buf[len - TAG..]);
        buf.truncate(len - TAG);
        self.cipher
            .decrypt_in_place_detached(&nonce(self.counter), &header, &mut buf, &tag)
            .map_err(|_| invalid("record failed authentication"))?;
        self.counter += 1;
        let kind = buf.remove(0);
        match kind {
            JSON => Ok(Record::Json(buf)),
            DATA => Ok(Record::Data(buf)),
            _ => Err(invalid("unknown record type")),
        }
    }

    pub fn json<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        self.next()?.parse()
    }

    pub fn get_ref(&self) -> &R {
        &self.inner
    }
}
