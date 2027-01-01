//! Relay 22 event envelopes for an ordered, reliable connection.
//!
//! The transport is responsible for authenticating peers and enforcing frame
//! size limits before allocation. Resolve route IDs in a local allowlist.
//! The network never supplies a method name or executable code.
#![forbid(unsafe_code)]
pub mod position;

use std::collections::{BTreeMap, VecDeque};

const DATA: &[u8; 4] = b"RE22";
const ACK: &[u8; 4] = b"RA22";
const HEADER: usize = 4 + 8 + 64 + 4;
pub const MAX_PAYLOAD: usize = 65_536;
pub const MAX_FRAME: usize = HEADER + MAX_PAYLOAD;
pub const WINDOW: usize = 128;
pub const MAX_PEERS: usize = 256;

/// Use a connection identity from the server, never a field from the frame.
pub type Peer = u128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Frame,
    Length,
    Route,
    Stale,
    PeerCapacity,
    WindowFull,
    Exhausted,
    Receipt,
}

fn valid_route(key: &[u8]) -> bool {
    key.len() == 64 && key.iter().all(|v| matches!(v,b'0'..=b'9'|b'a'..=b'f'))
}

/// One server's send state. A peer can see gaps in the global sequence
/// whenever other players receive events between two of its frames.
#[derive(Default)]
pub struct Sender {
    serial: u64,
    pending: BTreeMap<Peer, VecDeque<u64>>,
}

#[derive(Debug)]
#[must_use]
pub struct Outbound {
    pub sequence: u64,
    pub bytes: Vec<u8>,
}

impl Sender {
    pub fn pending(&self, peer: Peer) -> usize {
        self.pending.get(&peer).map_or(0, VecDeque::len)
    }

    /// Issue and reserve together. Cancel if the transport rejects the send.
    pub fn issue(&mut self, peer: Peer, route: &str, payload: &[u8]) -> Result<Outbound, Error> {
        if !valid_route(route.as_bytes()) {
            return Err(Error::Route);
        }
        if payload.len() > MAX_PAYLOAD {
            return Err(Error::Length);
        }
        if !self.pending.contains_key(&peer) && self.pending.len() >= MAX_PEERS {
            return Err(Error::PeerCapacity);
        }
        if self.pending(peer) >= WINDOW {
            return Err(Error::WindowFull);
        }
        let seq = self.serial.checked_add(1).ok_or(Error::Exhausted)?;
        let mut bytes = Vec::with_capacity(HEADER + payload.len());
        bytes.extend(DATA);
        bytes.extend(seq.to_be_bytes());
        bytes.extend(route.as_bytes());
        bytes.extend((payload.len() as u32).to_be_bytes());
        bytes.extend(payload);
        self.serial = seq;
        self.pending.entry(peer).or_default().push_back(seq);
        Ok(Outbound {
            sequence: seq,
            bytes,
        })
    }

    /// Retire the oldest pending event only after an exact matching receipt.
    pub fn confirm(&mut self, peer: Peer, body: &[u8]) -> Result<u64, Error> {
        if body.len() != 12 || &body[..4] != ACK {
            return Err(Error::Receipt);
        }
        let seq = u64::from_be_bytes(body[4..].try_into().unwrap());
        let q = self.pending.get_mut(&peer).ok_or(Error::Receipt)?;
        if q.front() != Some(&seq) {
            return Err(Error::Receipt);
        }
        q.pop_front();
        if q.is_empty() {
            self.pending.remove(&peer);
        }
        Ok(seq)
    }

    pub fn cancel(&mut self, peer: Peer, sequence: u64) {
        if let Some(q) = self.pending.get_mut(&peer) {
            q.retain(|v| *v != sequence);
            if q.is_empty() {
                self.pending.remove(&peer);
            }
        }
    }

    pub fn disconnect(&mut self, peer: Peer) {
        self.pending.remove(&peer);
    }
}

/// Allocate one receiver per connection and drop it on disconnect.
#[derive(Default)]
pub struct Receiver {
    last: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReceiveError<E> {
    Protocol(Error),
    Delivery(E),
}

impl Receiver {
    /// Resolve and process the payload before advancing the cursor. A failed
    /// delivery produces no acknowledgment. Stop the stream or retry that
    /// frame before reading another frame if delivery fails.
    pub fn receive<E>(
        &mut self,
        bytes: &[u8],
        deliver: impl FnOnce(&str, &[u8]) -> Result<(), E>,
    ) -> Result<[u8; 12], ReceiveError<E>> {
        use ReceiveError::{Delivery, Protocol};
        if !(HEADER..=MAX_FRAME).contains(&bytes.len()) || &bytes[..4] != DATA {
            return Err(Protocol(Error::Frame));
        }
        let seq = u64::from_be_bytes(bytes[4..12].try_into().unwrap());
        if seq <= self.last {
            return Err(Protocol(Error::Stale));
        }
        if u32::from_be_bytes(bytes[76..80].try_into().unwrap()) as usize != bytes.len() - HEADER {
            return Err(Protocol(Error::Length));
        }
        if !valid_route(&bytes[12..76]) {
            return Err(Protocol(Error::Route));
        }
        let route = std::str::from_utf8(&bytes[12..76]).map_err(|_| Protocol(Error::Route))?;
        deliver(route, &bytes[HEADER..]).map_err(Delivery)?;
        self.last = seq;
        let mut ack = [0u8; 12];
        ack[..4].copy_from_slice(ACK);
        ack[4..].copy_from_slice(&seq.to_be_bytes());
        Ok(ack)
    }
}
