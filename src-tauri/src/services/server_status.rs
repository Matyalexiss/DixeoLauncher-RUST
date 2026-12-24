use crate::models::{ServerStatus, DEFAULT_SERVER_ADDRESS};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const DEFAULT_PORT: u16 = 25565;
const PROTOCOL_1_21_4: i32 = 769;
const IO_TIMEOUT: Duration = Duration::from_millis(3500);

pub async fn ping_server(raw_address: &str) -> ServerStatus {
    let addr = if raw_address.trim().is_empty() {
        DEFAULT_SERVER_ADDRESS
    } else {
        raw_address.trim()
    };

    let (host, port) = if let Some(idx) = addr.rfind(':') {
        if let Ok(p) = addr[idx + 1..].parse::<u16>() {
            (&addr[..idx], p)
        } else {
            (addr, DEFAULT_PORT)
        }
    } else {
        (addr, DEFAULT_PORT)
    };

    match timeout(IO_TIMEOUT, ping_internal(host, port)).await {
        Ok(Ok(status)) => status,
        _ => ServerStatus {
            online: false,
            online_players: 0,
            max_players: 0,
            ping_ms: -1,
            label: "OFFLINE / EN ESPERA".to_string(),
        },
    }
}

async fn ping_internal(host: &str, port: u16) -> std::io::Result<ServerStatus> {
    let start = Instant::now();
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.set_nodelay(true)?;

    // Handshake packet (ID 0x00) nextState = 1 (Status)
    let mut handshake = Vec::with_capacity(host.len() + 16);
    write_varint(&mut handshake, 0x00);
    write_varint(&mut handshake, PROTOCOL_1_21_4);
    let host_bytes = host.as_bytes();
    write_varint(&mut handshake, host_bytes.len() as i32);
    handshake.extend_from_slice(host_bytes);
    handshake.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut handshake, 1);

    send_packet(&mut stream, &handshake).await?;
    // Status request packet (ID 0x00)
    send_packet(&mut stream, &[0x00]).await?;

    let _packet_len = read_varint(&mut stream).await?;
    let packet_id = read_varint(&mut stream).await?;
    if packet_id != 0x00 {
        let ping_ms = start.elapsed().as_millis().max(1) as i64;
        return Ok(ServerStatus {
            online: true,
            online_players: -1,
            max_players: -1,
            ping_ms,
            label: format!("ONLINE · {ping_ms}ms"),
        });
    }

    let json_len = (read_varint(&mut stream).await?).clamp(0, 65536) as usize;
    let mut json_buf = vec![0u8; json_len];
    stream.read_exact(&mut json_buf).await?;
    let ping_ms = start.elapsed().as_millis().max(1) as i64;

    let mut online = -1i32;
    let mut max = -1i32;
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&json_buf) {
        if let Some(players) = val.get("players").and_then(|p| p.as_object()) {
            if let Some(o) = players.get("online").and_then(|v| v.as_i64()) {
                online = o as i32;
            }
            if let Some(m) = players.get("max").and_then(|v| v.as_i64()) {
                max = m as i32;
            }
        }
    }

    let label = if online >= 0 && max >= 0 {
        format!("ONLINE · {online}/{max} · {ping_ms}ms")
    } else {
        format!("ONLINE · {ping_ms}ms")
    };

    Ok(ServerStatus {
        online: true,
        online_players: online,
        max_players: max,
        ping_ms,
        label,
    })
}

async fn send_packet(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let mut len_buf = Vec::with_capacity(5);
    write_varint(&mut len_buf, payload.len() as i32);
    stream.write_all(&len_buf).await?;
    stream.write_all(payload).await?;
    stream.flush().await
}

fn write_varint(buf: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        if (v & !0x7F) == 0 {
            buf.push(v as u8);
            return;
        }
        buf.push(((v & 0x7F) | 0x80) as u8);
        v >>= 7;
    }
}

async fn read_varint(stream: &mut TcpStream) -> std::io::Result<i32> {
    let mut num_read = 0u32;
    let mut result = 0i32;
    loop {
        let mut byte = [0u8; 1];
        stream.read_exact(&mut byte).await?;
        let read = byte[0];
        let value = (read & 0b0111_1111) as i32;
        result |= value << (7 * num_read);
        num_read += 1;
        if num_read > 5 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "VarInt demasiado grande",
            ));
        }
        if (read & 0b1000_0000) == 0 {
            break;
        }
    }
    Ok(result)
}
