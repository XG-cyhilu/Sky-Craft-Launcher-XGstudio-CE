//! 下载器：断点覆盖、SHA1 校验、镜像回退、取消支持。

use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

use super::util::{ensure_dir, file_size, http, sha1_file, sleep_ms, Cancel};

#[derive(Clone, Debug)]
pub struct Task {
    pub urls: Vec<String>,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub verify_hash: bool,
    pub label: Option<String>,
}

impl Task {
    pub fn new(urls: Vec<String>, dest: PathBuf) -> Self {
        Self {
            urls,
            dest,
            sha1: None,
            size: None,
            verify_hash: false,
            label: None,
        }
    }

    pub fn with_sha1(mut self, sha1: Option<String>) -> Self {
        self.sha1 = sha1;
        self
    }

    pub fn with_size(mut self, size: Option<u64>) -> Self {
        self.size = size;
        self
    }

    pub fn verify(mut self) -> Self {
        self.verify_hash = true;
        self
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

pub struct Outcome {
    pub downloaded: bool,
    pub bytes: u64,
}

async fn download_once(
    url: &str,
    task: &Task,
    cancel: Option<&Cancel>,
    mut on_bytes: impl FnMut(u64),
) -> Result<u64, String> {
    if let Some(c) = cancel {
        c.check()?;
    }
    let res = http()
        .get(url)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| format!("连接失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    if let Some(parent) = task.dest.parent() {
        ensure_dir(parent).await.map_err(|e| e.to_string())?;
    }
    let part = PathBuf::from(format!("{}.part", task.dest.to_string_lossy()));
    let _ = tokio::fs::remove_file(&part).await;

    let mut file = tokio::fs::File::create(&part)
        .await
        .map_err(|e| format!("无法写入 {}：{e}", part.display()))?;
    let mut received: u64 = 0;
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if let Some(c) = cancel {
            if c.cancelled() {
                drop(file);
                let _ = tokio::fs::remove_file(&part).await;
                return Err("已取消".into());
            }
        }
        let chunk = chunk.map_err(|e| format!("下载中断：{e}"))?;
        received += chunk.len() as u64;
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("写入失败：{e}"))?;
        on_bytes(chunk.len() as u64);
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);

    if let Some(sha) = &task.sha1 {
        let got = sha1_file(&part).await?;
        if !got.eq_ignore_ascii_case(sha) {
            let _ = tokio::fs::remove_file(&part).await;
            return Err("SHA1 校验失败".into());
        }
    }
    if let Some(size) = task.size {
        if size > 0 && received != size {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(format!("文件大小不符 ({received}/{size})"));
        }
    }
    tokio::fs::rename(&part, &task.dest)
        .await
        .map_err(|e| format!("重命名失败：{e}"))?;
    Ok(received)
}

/// 已存在且校验通过则跳过，否则按候选地址重试下载。
pub async fn ensure_file(
    task: &Task,
    cancel: Option<&Cancel>,
    mut on_bytes: impl FnMut(u64),
) -> Result<Outcome, String> {
    let size = file_size(&task.dest).await;
    if size >= 0 {
        let size_ok = match task.size {
            Some(expected) if expected > 0 => size as u64 == expected,
            _ => true,
        };
        if size_ok {
            if task.verify_hash {
                if let Some(sha) = &task.sha1 {
                    if let Ok(got) = sha1_file(&task.dest).await {
                        if got.eq_ignore_ascii_case(sha) {
                            return Ok(Outcome {
                                downloaded: false,
                                bytes: size as u64,
                            });
                        }
                    }
                } else {
                    return Ok(Outcome {
                        downloaded: false,
                        bytes: size as u64,
                    });
                }
            } else {
                return Ok(Outcome {
                    downloaded: false,
                    bytes: size as u64,
                });
            }
        }
    }

    let mut last_err = String::from("未知错误");
    for url in &task.urls {
        for attempt in 0..2 {
            if let Some(c) = cancel {
                c.check()?;
            }
            match download_once(url, task, cancel, &mut on_bytes).await {
                Ok(bytes) => {
                    return Ok(Outcome {
                        downloaded: true,
                        bytes,
                    })
                }
                Err(e) => {
                    if e == "已取消" {
                        return Err(e);
                    }
                    last_err = e;
                    sleep_ms(400 + attempt as u64 * 800).await;
                }
            }
        }
    }
    Err(format!(
        "下载失败：{} ({})",
        task.label.clone().unwrap_or_else(|| task.dest.display().to_string()),
        last_err
    ))
}

/// 下载到内存（小文件）。
pub async fn fetch_bytes(url: &str, insecure: bool) -> Result<Vec<u8>, String> {
    let client = if insecure { super::util::http_insecure() } else { http() };
    let res = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("请求失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    Ok(res.bytes().await.map_err(|e| e.to_string())?.to_vec())
}

pub async fn fetch_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let res = http().get(url).send().await.map_err(|e| format!("请求失败：{e}"))?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    res.json::<T>().await.map_err(|e| format!("解析失败：{e}"))
}

pub fn dest_of(dir: &Path, rel: &str) -> PathBuf {
    super::util::normalize_join(dir, rel)
}