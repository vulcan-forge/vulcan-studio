//! Protocol 3 action packets with a u16 BE wire length. No camera, status or
//! agent payloads can enter this socket. Reuse scratch space for every renewal.
use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn number(out: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7
    }
    out.push(n as u8);
}

fn bytes(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    number(out, value.len() as u64);
    out.extend_from_slice(value);
}

fn group(out: &mut Vec<u8>, tag: u8, first: u8, values: &[f32]) {
    out.extend([tag, 5 * values.len() as u8]);
    for (i, value) in values.iter().enumerate() {
        out.push((first + i as u8) * 8 + 5);
        out.extend(value.to_le_bytes());
    }
}

pub(super) fn encode(out: &mut Vec<u8>, binding: &str, expires: u64, action: Action) {
    out.clear();
    out.extend([0, 0]);
    match action {
        Action::Base(v) => {
            group(out, 34, 1, &v);
            for key in ["x.vel", "y.vel", "theta.vel"] {
                bytes(out, 58, key.as_bytes())
            }
        }
        Action::Lift(z) => {
            group(out, 26, 1, &[z]);
            bytes(out, 58, b"z.pos");
        }
        Action::Joint {
            index,
            target,
            feedback,
        } => {
            let left = index < 6;
            group(
                out,
                if left { 10 } else { 18 },
                (index % 6 + 1) as u8,
                &[target],
            );
            out.extend([if left { 40 } else { 48 }, 0]);
            bytes(out, 58, Action::key(index).as_bytes());
            bytes(
                out,
                58,
                if left {
                    b"untorque_left"
                } else {
                    b"untorque_right"
                },
            );
            if feedback {
                out.extend([88, 1])
            }
        }
        Action::Stop => {
            out.extend([72, 1]);
            bytes(out, 58, b"stop_motion");
        }
    }
    out.extend([64, 3, 80]);
    number(out, expires);
    bytes(out, 98, binding.as_bytes());
    bytes(out, 106, uuid::Uuid::new_v4().as_bytes());
    let length = (out.len() - 2) as u16;
    out[..2].copy_from_slice(&length.to_be_bytes());
}

pub(super) async fn connect(endpoint: SocketAddr, binding: &str) -> io::Result<TcpStream> {
    let mut socket = TcpStream::connect(endpoint).await?;
    socket.set_nodelay(true)?;
    let mut hello = Vec::with_capacity(binding.len() + 2);
    hello.extend((binding.len() as u16).to_be_bytes());
    hello.extend(binding.as_bytes());
    socket.write_all(&hello).await?;
    if socket.read_u8().await? != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(socket)
}
