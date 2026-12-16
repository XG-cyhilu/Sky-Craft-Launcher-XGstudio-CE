//! 服务器列表：解析/写入 servers.dat（NBT）与图标拉取。

use std::io::{Cursor, Read, Write};
use std::path::Path;

use base64::Engine;

use super::types::ServerEntry;
use super::util::http;

const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_INT: u8 = 3;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;

fn read_u16(c: &mut Cursor<&[u8]>) -> std::io::Result<u16> {
    let mut b = [0u8; 2];
    c.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

fn read_string(c: &mut Cursor<&[u8]>) -> std::io::Result<String> {
    let len = read_u16(c)? as usize;
    let mut buf = vec![0u8; len];
    c.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn skip_payload(c: &mut Cursor<&[u8]>, tag: u8) -> std::io::Result<()> {
    match tag {
        TAG_BYTE => {
            let mut b = [0u8; 1];
            c.read_exact(&mut b)?;
        }
        TAG_INT => {
            let mut b = [0u8; 4];
            c.read_exact(&mut b)?;
        }
        TAG_STRING => {
            let _ = read_string(c)?;
        }
        TAG_LIST => {
            let item = {
                let mut b = [0u8; 1];
                c.read_exact(&mut b)?;
                b[0]
            };
            let len = {
                let mut b = [0u8; 4];
                c.read_exact(&mut b)?;
                i32::from_be_bytes(b)
            };
            for _ in 0..len.max(0) {
                skip_payload(c, item)?;
            }
        }
        TAG_COMPOUND => loop {
            let t = {
                let mut b = [0u8; 1];
                c.read_exact(&mut b)?;
                b[0]
            };
            if t == TAG_END {
                break;
            }
            let _ = read_string(c)?;
            skip_payload(c, t)?;
        },
        _ => {
            // 未支持的类型：交给调用方忽略
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unsupported nbt tag",
            ));
        }
    }
    Ok(())
}

fn parse_servers(c: &mut Cursor<&[u8]>) -> std::io::Result<Vec<ServerEntry>> {
    let mut out = Vec::new();
    loop {
        let tag = {
            let mut b = [0u8; 1];
            c.read_exact(&mut b)?;
            b[0]
        };
        if tag == TAG_END {
            break;
        }
        let name = read_string(c)?;
        if tag == TAG_LIST && name == "servers" {
            let item = {
                let mut b = [0u8; 1];
                c.read_exact(&mut b)?;
                b[0]
            };
            let len = {
                let mut b = [0u8; 4];
                c.read_exact(&mut b)?;
                i32::from_be_bytes(b)
            };
            for _ in 0..len.max(0) {
                if item != TAG_COMPOUND {
                    skip_payload(c, item)?;
                    continue;
                }
                let mut entry = ServerEntry::default();
                loop {
                    let t = {
                        let mut b = [0u8; 1];
                        c.read_exact(&mut b)?;
                        b[0]
                    };
                    if t == TAG_END {
                        break;
                    }
                    let key = read_string(c)?;
                    match (t, key.as_str()) {
                        (TAG_STRING, "name") => entry.name = read_string(c)?,
                        (TAG_STRING, "ip") => entry.ip = read_string(c)?,
                        _ => skip_payload(c, t)?,
                    }
                }
                out.push(entry);
            }
        } else {
            skip_payload(c, tag)?;
        }
    }
    Ok(out)
}

pub async fn read_servers(game_dir: &str) -> Vec<ServerEntry> {
    let path = Path::new(game_dir).join("servers.dat");
    let Ok(bytes) = tokio::fs::read(&path).await else {
        return Vec::new();
    };
    let mut cursor = Cursor::new(bytes.as_slice());
    parse_servers(&mut cursor).unwrap_or_default()
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    out.write_all(&(bytes.len() as u16).to_be_bytes()).unwrap();
    out.write_all(bytes).unwrap();
}

pub async fn write_servers(game_dir: &str, entries: &[ServerEntry]) -> Result<(), String> {
    std::fs::create_dir_all(game_dir).map_err(|e| e.to_string())?;
    let mut out: Vec<u8> = Vec::new();
    out.push(TAG_COMPOUND);
    write_string(&mut out, "");
    out.push(TAG_LIST);
    write_string(&mut out, "servers");
    out.push(TAG_COMPOUND);
    out.write_all(&(entries.len() as i32).to_be_bytes()).unwrap();
    for entry in entries {
        out.push(TAG_STRING);
        write_string(&mut out, "name");
        write_string(&mut out, &entry.name);
        out.push(TAG_STRING);
        write_string(&mut out, "ip");
        write_string(&mut out, &entry.ip);
        out.push(TAG_BYTE);
        write_string(&mut out, "acceptTextures");
        out.push(0);
        out.push(TAG_END);
    }
    out.push(TAG_END);
    tokio::fs::write(Path::new(game_dir).join("servers.dat"), out)
        .await
        .map_err(|e| format!("写入 servers.dat 失败：{e}"))
}

/// 通过 mcsrvstat 拉取服务器图标（data URL）。
pub async fn fetch_server_icon(ip: &str) -> Option<String> {
    let url = format!("https://api.mcsrvstat.us/3/{}", ip);
    let res = http().get(&url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let value: serde_json::Value = res.json().await.ok()?;
    let icon = value.get("icon")?.as_str()?.to_string();
    if icon.is_empty() {
        return None;
    }
    Some(icon)
}

pub async fn server_icon_dir(game_dir: &str) -> String {
    let dir = Path::new(game_dir).join("servers");
    let _ = tokio::fs::create_dir_all(&dir).await;
    dir.to_string_lossy().to_string()
}

pub fn decode_icon(data_url: &str) -> Option<Vec<u8>> {
    let b64 = data_url.split_once(',').map(|(_, v)| v)?;
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}