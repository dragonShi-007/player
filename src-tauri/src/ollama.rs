//! 本机 Ollama 客户端。只连回环地址、不跟随重定向、不走代理，拒绝云端模型（规则沿用 learn-site 的 video-subtitle-config.mjs）。
use crate::error::{AppError, AppResult};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;

/// 只接受 http://127.0.0.1:端口 或 http://[::1]:端口，返回规范化的 origin
pub fn local_url(value: &str) -> AppResult<String> {
    let invalid = || AppError::invalid("字幕翻译只接受本机回环地址，例如 http://127.0.0.1:11434");
    let rest = value.strip_prefix("http://").ok_or_else(invalid)?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains(['/', '?', '#', '@']) { return Err(invalid()); }
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (host, port) = inner.split_once("]:").ok_or_else(invalid)?;
        (format!("[{host}]"), port)
    } else {
        let (host, port) = authority.rsplit_once(':').ok_or_else(invalid)?;
        (host.to_string(), port)
    };
    if host != "127.0.0.1" && host != "[::1]" { return Err(invalid()); }
    let port: u16 = port.parse().map_err(|_| invalid())?;
    if port == 0 { return Err(invalid()); }
    Ok(format!("http://{host}:{port}"))
}

/// 模型名规则和 pipeline.py 的 MODEL_PATTERN 一致；名字里有 cloud 的是 Ollama 云端模型
pub fn valid_model(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && name.len() <= 200
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._:/-".contains(c))
        && !name.to_ascii_lowercase().contains("cloud")
}

#[derive(Clone)]
pub struct Ollama {
    base: String,
    client: reqwest::Client,
}

impl Ollama {
    pub fn new(base: &str) -> AppResult<Self> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|e| AppError::internal(format!("无法创建本地请求：{e}")))?;
        Ok(Self { base: local_url(base)?, client })
    }

    pub fn base(&self) -> &str { &self.base }

    async fn request(&self, endpoint: &str, body: Option<Value>, timeout: Duration) -> AppResult<Value> {
        let url = format!("{}{endpoint}", self.base);
        let request = match body {
            Some(body) => self.client.post(url).json(&body),
            None => self.client.get(url),
        };
        let response = request.timeout(timeout).send().await
            .map_err(|e| AppError::unavailable(if e.is_timeout() { "本地 Ollama 响应超时".to_string() } else { "无法连接本机 Ollama，请在设置里重新启动翻译服务".to_string() }))?;
        let status = response.status();
        if !status.is_success() {
            return Err(AppError::unavailable(format!("本地 Ollama 返回 {}", status.as_u16())));
        }
        let bytes = response.bytes().await.map_err(|_| AppError::unavailable("本地 Ollama 连接中断"))?;
        if bytes.len() > 8 * 1024 * 1024 { return Err(AppError::internal("本地 Ollama 返回内容过大")); }
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub async fn version(&self) -> AppResult<String> {
        let value = self.request("/api/version", None, Duration::from_secs(3)).await?;
        Ok(value["version"].as_str().unwrap_or("").to_string())
    }

    /// 已完整安装在本机的模型（排除云端模型）
    pub async fn local_models(&self) -> AppResult<Vec<Value>> {
        let value = self.request("/api/tags", None, Duration::from_secs(5)).await?;
        Ok(value["models"].as_array().map(|models| models.iter().filter(|m| m.get("remote_model").is_none() && m.get("remote_host").is_none())
            .filter(|m| m["name"].as_str().is_some_and(valid_model))
            .map(|m| json!({"name":m["name"],"bytes":m["size"].as_u64()})).collect()).unwrap_or_default())
    }

    /// 确认模型权重在本机：要有 model_info，且不能是远程模型
    pub async fn verify_local(&self, model: &str) -> AppResult<()> {
        if !valid_model(model) { return Err(AppError::invalid("请选择已安装的本地模型")); }
        let info = self.request("/api/show", Some(json!({ "model": model })), Duration::from_secs(10)).await
            .map_err(|e| if e.message.contains("404") { AppError::invalid(format!("本机还没有安装模型 {model}")) } else { e })?;
        let has_info = info["model_info"].as_object().is_some_and(|o| !o.is_empty());
        if info.get("remote_model").is_some() || info.get("remote_host").is_some() || !has_info {
            return Err(AppError::invalid("仅支持完整安装在本机的模型"));
        }
        Ok(())
    }

    pub async fn chat(&self, body: Value, timeout: Duration) -> AppResult<Value> {
        self.request("/api/chat", Some(body), timeout).await
    }

    /// 下载模型，流式回调 (已下载字节, 总字节, 状态文字)。Ollama 自己负责断点续传。
    pub async fn pull<F>(&self, model: &str, cancel: &crate::worker::Cancel, mut on_progress: F) -> AppResult<()>
    where
        F: FnMut(u64, u64, &str),
    {
        if !valid_model(model) { return Err(AppError::invalid("模型名称无效")); }
        let response = self.client.post(format!("{}/api/pull", self.base)).json(&json!({ "model": model, "stream": true }))
            .send().await.map_err(|_| AppError::unavailable("无法连接本机 Ollama"))?;
        if !response.status().is_success() {
            return Err(AppError::unavailable(format!("下载模型失败：Ollama 返回 {}", response.status().as_u16())));
        }
        let mut stream = response.bytes_stream();
        let mut pending = Vec::new();
        while let Some(chunk) = stream.next().await {
            if cancel.is_cancelled() { return Err(AppError::busy("已取消下载")); }
            let chunk = chunk.map_err(|_| AppError::unavailable("模型下载连接中断，可以重试，已下载的部分会保留"))?;
            pending.extend_from_slice(&chunk);
            while let Some(position) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=position).collect();
                let Ok(event) = serde_json::from_slice::<Value>(&line) else { continue };
                if let Some(error) = event["error"].as_str() {
                    return Err(AppError::unavailable(format!("下载模型失败：{error}")));
                }
                let status = event["status"].as_str().unwrap_or("");
                on_progress(event["completed"].as_u64().unwrap_or(0), event["total"].as_u64().unwrap_or(0), status);
                if status == "success" { return Ok(()); }
            }
            if pending.len() > 1024 * 1024 { pending.clear(); }
        }
        Err(AppError::unavailable("模型下载未完成，可以重试"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_http_urls_are_accepted() {
        assert_eq!(local_url("http://127.0.0.1:11434").unwrap(), "http://127.0.0.1:11434");
        assert_eq!(local_url("http://127.0.0.1:11435/").unwrap(), "http://127.0.0.1:11435");
        assert_eq!(local_url("http://[::1]:11434").unwrap(), "http://[::1]:11434");
        for bad in ["https://127.0.0.1:11434", "http://localhost:11434", "http://10.0.0.2:11434", "http://127.0.0.1:11434/api",
            "http://user@127.0.0.1:11434", "http://127.0.0.1", "http://127.0.0.1:0", "http://127.0.0.1.evil.com:80", "http://127.0.0.1:11434?x"] {
            assert!(local_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn model_names_follow_the_worker_rules() {
        assert!(valid_model("gemma3:12b"));
        assert!(valid_model("qwen2.5:7b-instruct-q4_K_M"));
        assert!(!valid_model("gpt-oss:120b-cloud"));
        assert!(!valid_model("-rm"));
        assert!(!valid_model("a b"));
        assert!(!valid_model(""));
    }
}
