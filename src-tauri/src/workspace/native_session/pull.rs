//! The Kiosk sends one protocol-3 protobuf per ZMTP PUSH. Use the narrow
//! 3.0 NULL/PULL subset on this trusted LAN connection. Enforce limits before
//! allocating, reject multipart frames and never advertise command support.
use prost::bytes::{Bytes, BytesMut};
use std::{io, net::SocketAddr};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;
const MAX_BYTES: usize = 6 * 1024 * 1024;

pub(super) struct Pull {
    input: BufReader<TcpStream>,
    buffer: BytesMut,
}

impl Pull {
    pub async fn connect(address: SocketAddr) -> io::Result<Self> {
        let mut socket = TcpStream::connect(address).await?;
        socket.set_nodelay(true)?;
        let mut hello = [0u8; 64];
        hello[0] = 0xff;
        hello[8] = 1;
        hello[9] = 0x7f;
        hello[10] = 3;
        hello[12..16].copy_from_slice(b"NULL");
        socket.write_all(&hello).await?;
        let mut peer = [0; 64];
        socket.read_exact(&mut peer).await?;
        if peer[0] != 0xff || peer[9] != 0x7f || peer[10] != 3 || peer[12..32] != hello[12..32] {
            return Err(INVALID.into());
        }
        socket
            .write_all(b"\x04\x1a\x05READY\x0bSocket-Type\x00\x00\x00\x04PULL")
            .await?;
        let mut link = Self {
            input: BufReader::with_capacity(16 * 1024, socket),
            buffer: BytesMut::new(),
        };
        let ready = link.frame(true).await?;
        if !ready.starts_with(b"\x05READY\x0bSocket-Type\x00\x00\x00\x04PUSH") {
            return Err(INVALID.into());
        }
        Ok(link)
    }

    pub async fn next(&mut self) -> io::Result<Bytes> {
        self.frame(false).await
    }

    async fn frame(&mut self, command: bool) -> io::Result<Bytes> {
        let flags = self.input.read_u8().await?;
        if flags & !2 != if command { 4 } else { 0 } {
            return Err(INVALID.into());
        }
        let count = if flags & 2 == 0 {
            u64::from(self.input.read_u8().await?)
        } else {
            self.input.read_u64().await?
        };
        let max = if command { 4096 } else { MAX_BYTES };
        if count == 0 || count > max as u64 {
            return Err(INVALID.into());
        }
        let size = count as usize;
        self.buffer.reserve(size);
        let mut limited = (&mut self.input).take(count);
        while self.buffer.len() < size {
            if limited.read_buf(&mut self.buffer).await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Ok(self.buffer.split_to(size).freeze())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn handshake_and_frame_bounds() {
        for bad in [vec![1, 3], vec![4, 6], vec![2, 0, 0, 0, 0, 0, 128, 0, 0]] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let peer = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = [0; 64];
                stream.read_exact(&mut buf).await.unwrap();
                stream.write_all(&buf).await.unwrap();
                let mut ready = [0; 28];
                stream.read_exact(&mut ready).await.unwrap();
                assert_eq!(&ready[24..], b"PULL");
                ready[24..].copy_from_slice(b"PUSH");
                stream.write_all(&ready).await.unwrap();
                stream.write_all(b"\0\x03abc").await.unwrap();
                stream.write_all(&bad).await.unwrap();
            });
            let mut input = Pull::connect(addr).await.unwrap();
            assert_eq!(&input.next().await.unwrap()[..], b"abc");
            assert!(input.next().await.is_err());
            peer.await.unwrap();
        }
    }
}
