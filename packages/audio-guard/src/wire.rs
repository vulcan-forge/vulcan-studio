//! Only the bounded single-frame protocol used by the existing audio service.
use super::{io, Read, Value, Write, INVALID};
const DEALER: &[u8] = b"\x05READY\x0bSocket-Type\x00\x00\x00\x06DEALER";
const ROUTER: &[u8] = b"\x05READY\x0bSocket-Type\x00\x00\x00\x06ROUTER";
const LIMIT: usize = 16384;
fn greeting() -> [u8; 64] {
    let mut bytes = [0; 64];
    bytes[0] = 255;
    bytes[8..11].copy_from_slice(&[1, 127, 3]);
    bytes[12..16].copy_from_slice(b"NULL");
    bytes
}
fn check(reader: &mut impl Read) -> io::Result<()> {
    let mut peer = [0; 64];
    reader.read_exact(&mut peer)?;
    if peer[0] != 255 || peer[9..11] != [127, 3] || peer[12..32] != greeting()[12..32] {
        return Err(INVALID.into());
    }
    Ok(())
}
pub fn client(socket: &mut (impl Read + Write)) -> io::Result<()> {
    socket.write_all(&greeting())?;
    check(socket)?;
    write(socket, 4, DEALER)?;
    if !frame(socket, 4)?.starts_with(ROUTER) {
        return Err(INVALID.into());
    }
    Ok(())
}
pub fn server(reader: &mut impl Read, writer: &mut impl Write) -> io::Result<()> {
    check(reader)?;
    writer.write_all(&greeting())?;
    writer.flush()?;
    if frame(reader, 4)? != DEALER {
        return Err(INVALID.into());
    }
    write(writer, 4, ROUTER)
}
fn write(writer: &mut impl Write, flag: u8, data: &[u8]) -> io::Result<()> {
    if data.len() > LIMIT {
        return Err(INVALID.into());
    }
    if data.len() > 255 {
        writer.write_all(&[flag | 2])?;
        writer.write_all(&(data.len() as u64).to_be_bytes())?;
    } else {
        writer.write_all(&[flag, data.len() as u8])?;
    }
    writer.write_all(data)?;
    writer.flush()
}
fn frame(reader: &mut impl Read, flag: u8) -> io::Result<Vec<u8>> {
    let mut first = [0; 2];
    reader.read_exact(&mut first)?;
    if first[0] & !2 != flag {
        return Err(INVALID.into());
    }
    let size = if first[0] & 2 != 0 {
        let mut n = [0; 8];
        n[0] = first[1];
        reader.read_exact(&mut n[1..])?;
        u64::from_be_bytes(n)
    } else {
        u64::from(first[1])
    };
    if !(1..=LIMIT as u64).contains(&size) {
        return Err(INVALID.into());
    }
    let mut data = vec![0; size as usize];
    reader.read_exact(&mut data)?;
    Ok(data)
}
pub fn receive(reader: &mut impl Read) -> io::Result<Value> {
    Ok(serde_json::from_slice(&frame(reader, 0)?)?)
}
pub fn send(writer: &mut impl Write, msg: &Value) -> io::Result<()> {
    write(writer, 0, &serde_json::to_vec(msg)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_handshake_and_reply() {
        use std::net::{TcpListener, TcpStream};
        use std::time::Duration;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let timeout = Some(Duration::from_secs(3));
        let peer = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(timeout).unwrap();
            server(&mut socket.try_clone().unwrap(), &mut socket).unwrap();
            let request = receive(&mut socket).unwrap();
            send(&mut socket, &request).unwrap();
        });
        let mut socket = TcpStream::connect(address).unwrap();
        socket.set_read_timeout(timeout).unwrap();
        client(&mut socket).unwrap();
        let request = serde_json::json!({"id": "loopback", "data": "a".repeat(4096)});
        send(&mut socket, &request).unwrap();
        assert_eq!(receive(&mut socket).unwrap(), request);
        peer.join().unwrap();
    }

    #[test]
    fn bounded_audio_events() {
        for n in [10, 4096] {
            let msg = Value::String("a".repeat(n));
            let mut bytes = vec![];
            send(&mut bytes, &msg).unwrap();
            assert_eq!(receive(&mut bytes.as_slice()).unwrap(), msg);
        }
        assert!(receive(&mut [2, 255, 255, 255, 255, 255, 255, 255, 255].as_slice()).is_err());
        assert!(receive(&mut [1, 2, 123, 125].as_slice()).is_err());
    }
}
