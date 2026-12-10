//! The worker protocol: framed JSON messages with an optional binary payload, over TCP.
//!
//! Frame: `u32 header length | u64 payload length | header (JSON) | payload | 32-byte tag`. Before the handshake
//! ends the tag is zero; after it, the tag is HMAC-SHA-256(session key, direction, sequence, lengths, header,
//! payload). A frame with a bad tag ends the connection.

use std::io::{BufReader, BufWriter, Read, Write};
use std::net::TcpStream;

use serde::{Deserialize, Serialize};

use crate::WorkerInfo;
use crate::auth::{self, Hmac, Key};
use crate::job::{JobFile, RemoteJob};

pub const PROTOCOL: u32 = 1;
const MAX_HEADER: u32 = 8 * 1024 * 1024;
/// Largest payload of one frame (a BSP, a VMF, a texture).
pub const MAX_PAYLOAD: u64 = 3 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    /// Client: opens the handshake.
    Hello { protocol: u32, nonce: String },
    /// Worker: its nonce.
    Challenge { protocol: u32, nonce: String },
    /// Client: proof of the password.
    Auth { proof: String },
    /// Worker: its own proof and what it is.
    Welcome { proof: String, info: WorkerInfo },
    /// Either side: no (bad password, busy, bad job...).
    Denied { reason: String },
    Ping,
    /// Worker: alive; how many jobs it runs now.
    Pong { busy: u32 },
    /// Client: a job. The worker answers with Need.
    Job { job: RemoteJob },
    /// Worker: the files (by hash) it does not have in its cache.
    Need { sha256: Vec<String> },
    /// Client: one file; the payload is its content.
    Blob {
        sha256: String,
        /// The payload is zlib-compressed.
        #[serde(default)]
        zlib: bool,
    },
    /// Worker: the job runs.
    Started,
    Step { index: usize, name: String },
    Log { line: String },
    Progress { fraction: f32 },
    /// Worker: the job ended; Output frames follow, one per file in `outputs`.
    Finished { success: bool, cancelled: bool, leaked: bool, total_ms: u64, error: Option<String>, outputs: Vec<JobFile> },
    /// Worker: one output file; the payload is its content.
    Output {
        path: String,
        #[serde(default)]
        zlib: bool,
    },
    /// Client: stop the running job.
    Cancel,
    Bye,
}

/// The sending half of a connection.
pub struct Sender {
    out: BufWriter<TcpStream>,
    key: Option<Key>,
    seq: u64,
    dir: u8,
}

/// The receiving half of a connection.
pub struct Receiver {
    inp: BufReader<TcpStream>,
    key: Option<Key>,
    seq: u64,
    dir: u8,
}

/// Which side of the connection this is (the tag covers the direction, so a frame cannot be reflected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Client,
    Worker,
}

pub fn split(stream: TcpStream, side: Side) -> std::io::Result<(Sender, Receiver)> {
    let _ = stream.set_nodelay(true);
    let read = stream.try_clone()?;
    let (out_dir, in_dir) = if side == Side::Client { (b'c', b'w') } else { (b'w', b'c') };
    Ok((
        Sender { out: BufWriter::with_capacity(256 * 1024, stream), key: None, seq: 0, dir: out_dir },
        Receiver { inp: BufReader::with_capacity(256 * 1024, read), key: None, seq: 0, dir: in_dir },
    ))
}

fn tag(key: &Key, dir: u8, seq: u64, header: &[u8], payload: &[u8]) -> Key {
    let mut h = Hmac::new(key);
    h.update(&[dir]);
    h.update(&seq.to_be_bytes());
    h.update(&(header.len() as u64).to_be_bytes());
    h.update(&(payload.len() as u64).to_be_bytes());
    h.update(header);
    h.update(payload);
    h.finish()
}

impl Sender {
    pub fn set_key(&mut self, key: Key) {
        self.key = Some(key);
    }

    pub fn send(&mut self, msg: &Msg) -> std::io::Result<()> {
        self.send_with(msg, &[])
    }

    pub fn send_with(&mut self, msg: &Msg, payload: &[u8]) -> std::io::Result<()> {
        let header = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
        let t = match &self.key {
            Some(k) => tag(k, self.dir, self.seq, &header, payload),
            None => [0u8; 32],
        };
        self.seq += 1;
        self.out.write_all(&u32::try_from(header.len()).map_err(std::io::Error::other)?.to_be_bytes())?;
        self.out.write_all(&(payload.len() as u64).to_be_bytes())?;
        self.out.write_all(&header)?;
        self.out.write_all(payload)?;
        self.out.write_all(&t)?;
        self.out.flush()
    }

    pub fn shutdown(&mut self) {
        let _ = self.out.flush();
        let _ = self.out.get_ref().shutdown(std::net::Shutdown::Both);
    }
}

impl Receiver {
    pub fn set_key(&mut self, key: Key) {
        self.key = Some(key);
    }

    pub fn stream(&self) -> &TcpStream {
        self.inp.get_ref()
    }

    /// Reads one frame. Errors: connection closed, malformed frame, or bad tag (InvalidData).
    pub fn recv(&mut self) -> std::io::Result<(Msg, Vec<u8>)> {
        let mut len4 = [0u8; 4];
        self.inp.read_exact(&mut len4)?;
        let mut len8 = [0u8; 8];
        self.inp.read_exact(&mut len8)?;
        let hlen = u32::from_be_bytes(len4);
        let plen = u64::from_be_bytes(len8);
        if hlen == 0 || hlen > MAX_HEADER || plen > MAX_PAYLOAD {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
        }
        if self.key.is_none() && (hlen > 64 * 1024 || plen > 0) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "unexpected frame before the handshake"));
        }
        let mut header = vec![0u8; hlen as usize];
        self.inp.read_exact(&mut header)?;
        let mut payload = vec![0u8; usize::try_from(plen).map_err(std::io::Error::other)?];
        self.inp.read_exact(&mut payload)?;
        let mut t = [0u8; 32];
        self.inp.read_exact(&mut t)?;
        if let Some(k) = &self.key
            && !auth::ct_eq(&t, &tag(k, self.dir, self.seq, &header, &payload))
        {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad frame tag (wrong password or tampering)"));
        }
        self.seq += 1;
        let msg: Msg = serde_json::from_slice(&header)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("bad message: {e}")))?;
        Ok((msg, payload))
    }
}

/// Compresses a payload when it saves at least 10 %. Returns (bytes, compressed).
pub fn pack(data: &[u8]) -> (Vec<u8>, bool) {
    use std::io::Write as _;
    if data.len() < 512 {
        return (data.to_vec(), false);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(data.len() / 2), flate2::Compression::new(6));
    if z.write_all(data).is_ok()
        && let Ok(out) = z.finish()
        && out.len() < data.len() / 10 * 9
    {
        return (out, true);
    }
    (data.to_vec(), false)
}

/// Undoes [`pack`]; `limit` caps the inflated size.
pub fn unpack(data: Vec<u8>, compressed: bool, limit: u64) -> std::io::Result<Vec<u8>> {
    if !compressed {
        return Ok(data);
    }
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data.as_slice()).take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "inflated payload too large"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn payloads_pack_and_unpack() {
        let text = b"versioninfo { }\n".repeat(200);
        let (z, c) = pack(&text);
        assert!(c && z.len() < text.len());
        assert_eq!(unpack(z, true, 1 << 20).unwrap(), text);
        let (raw, c) = pack(&[1, 2, 3]);
        assert!(!c);
        assert_eq!(unpack(raw, false, 10).unwrap(), vec![1, 2, 3]);
        let (z, _) = pack(&text);
        assert!(unpack(z, true, 10).is_err(), "a bomb is refused");
    }

    fn pair() -> ((Sender, Receiver), (Sender, Receiver)) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let c = TcpStream::connect(addr).unwrap();
        let (s, _) = l.accept().unwrap();
        (split(c, Side::Client).unwrap(), split(s, Side::Worker).unwrap())
    }

    #[test]
    fn frames_round_trip_with_and_without_key() {
        let ((mut ct, _cr), (_wt, mut wr)) = pair();
        ct.send(&Msg::Ping).unwrap();
        assert_eq!(wr.recv().unwrap().0, Msg::Ping);
        let k = [7u8; 32];
        ct.set_key(k);
        wr.set_key(k);
        ct.send_with(&Msg::Blob { sha256: "ab".into(), zlib: false }, b"hello").unwrap();
        let (m, p) = wr.recv().unwrap();
        assert_eq!(m, Msg::Blob { sha256: "ab".into(), zlib: false });
        assert_eq!(p, b"hello");
    }

    #[test]
    fn a_wrong_key_is_refused() {
        let ((mut ct, _cr), (_wt, mut wr)) = pair();
        ct.set_key([1u8; 32]);
        wr.set_key([2u8; 32]);
        ct.send(&Msg::Ping).unwrap();
        assert_eq!(wr.recv().unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn payloads_before_the_handshake_are_refused() {
        let ((mut ct, _cr), (_wt, mut wr)) = pair();
        ct.send_with(&Msg::Blob { sha256: "x".into(), zlib: false }, b"data").unwrap();
        assert!(wr.recv().is_err());
    }
}
