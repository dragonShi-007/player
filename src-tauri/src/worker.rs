//! 运行 Python 工作进程（worker/pipeline.py）。
//! stdout 每行一个进度事件，可附带单句识别结果或译文。完整时间轴通过本地文件读取。
//! 取消时结束整个进程树（macOS 进程组 / Windows Job Object），不依赖 Python 的信号处理。
use crate::error::{AppError, AppResult};
use crate::store::Job;
use process_wrap::tokio::*;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

const MAX_LINE: usize = 128 * 1024;

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq)]
pub struct WorkerEvent {
    pub stage: String,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub counts: Option<crate::store::Counts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognition: Option<Recognition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<Translation>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq)]
pub struct Recognition {
    pub language: String,
    pub segment: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Translation {
    pub id: usize,
    pub zh: String,
    pub translation_status: String,
    pub translation_error: String,
}

/// 一次工作进程调用需要的全部输入：可执行文件都来自安装包，模型和设置来自配置
#[derive(Debug, Clone)]
pub struct WorkerRuntime {
    pub python: PathBuf,
    pub script: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub ocr_helper: Option<PathBuf>,
    pub whisper: PathBuf,
    pub ollama: String,
    pub device: String,
}

/// 按任务生成 pipeline.py 的参数，和旧版 launchSubtitleWorker 一一对应
pub fn worker_args(job: &Job, plan: &RunPlan, directory: &Path, runtime: &WorkerRuntime) -> Vec<String> {
    let mut args = vec![
        runtime.script.display().to_string(),
        "--directory".into(), directory.display().to_string(),
        "--input".into(), job.input.clone(),
        "--whisper-model".into(), runtime.whisper.display().to_string(),
        "--translation-model".into(), job.model.clone(),
        "--language".into(), job.language.clone(),
        "--ollama-url".into(), runtime.ollama.clone(),
        "--device".into(), runtime.device.clone(),
        "--ffmpeg".into(), runtime.ffmpeg.display().to_string(),
        "--ffprobe".into(), runtime.ffprobe.display().to_string(),
    ];
    if let Some(helper) = &runtime.ocr_helper {
        args.extend(["--ocr-helper".into(), helper.display().to_string()]);
    }
    match plan.kind.as_str() {
        "prepare" => args.push("--prepare-only".into()),
        "retry" => {
            args.push("--retry-translations".into());
            if let Some(id) = plan.retry_segment { args.extend(["--segment-id".into(), id.to_string()]); }
        }
        "audio" => {
            args.push("--edit-audio".into());
            if plan.previous_state == "complete" && job.embed_subtitles { args.push("--preserve-subtitles".into()); }
        }
        "embedded" => {
            if let Some(embedded) = &job.embedded {
                args.extend(["--extract-subtitles".into(), "--subtitle-track".into(), embedded.track.to_string(),
                    "--subtitle-language".into(), embedded.language.clone()]);
                if let Some(companion) = embedded.companion { args.extend(["--companion-track".into(), companion.to_string()]); }
            }
        }
        "ocr" => {
            if let Some(ocr) = &job.ocr {
                args.extend(["--ocr-subtitles".into(), "--subtitle-language".into(), ocr.language.clone(),
                    "--ocr-interval".into(), ocr.interval.to_string(), "--ocr-crop".into(), ocr.crop.to_string()]);
            }
        }
        _ => {}
    }
    if plan.force_transcode { args.push("--force-transcode".into()); }
    let audio = plan.audio_options.as_ref().or(job.audio_options.as_ref());
    if let Some(options) = audio {
        args.extend(["--audio-options".into(), serde_json::to_string(options).unwrap_or_default()]);
    }
    if !job.embed_subtitles { args.push("--no-subtitle-mux".into()); }
    args
}

/// 本次运行与任务本身不同的部分（旧版里这些临时挂在 job 对象上）
#[derive(Debug, Clone, Default)]
pub struct RunPlan {
    pub kind: String,
    pub previous_state: String,
    pub previous_kind: String,
    pub force_transcode: bool,
    pub retry_segment: Option<u64>,
    pub audio_options: Option<crate::store::AudioOptions>,
}

/// 可从其他任务触发的取消信号
#[derive(Clone, Default)]
pub struct Cancel(Arc<(std::sync::atomic::AtomicBool, Notify)>);

impl Cancel {
    pub fn cancel(&self) {
        self.0 .0.store(true, std::sync::atomic::Ordering::SeqCst);
        self.0 .1.notify_waiters();
    }
    pub fn is_cancelled(&self) -> bool { self.0 .0.load(std::sync::atomic::Ordering::SeqCst) }
    async fn wait(&self) {
        let notified = self.0 .1.notified();
        if self.is_cancelled() { return; }
        notified.await;
    }
}

pub enum Outcome {
    Finished,
    Cancelled,
}

/// 离线环境：禁止 huggingface 联网和遥测，Python 按 UTF-8 输出（Windows 中文路径和字幕）
pub fn offline_env() -> Vec<(&'static str, &'static str)> {
    vec![("HF_HUB_OFFLINE", "1"), ("TRANSFORMERS_OFFLINE", "1"), ("HF_HUB_DISABLE_TELEMETRY", "1"), ("DO_NOT_TRACK", "1"),
        ("PYTHONUNBUFFERED", "1"), ("PYTHONUTF8", "1"), ("PYTHONIOENCODING", "utf-8"), ("PYTHONNOUSERSITE", "1")]
}

pub fn command(program: &Path, args: &[String]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    for (key, value) in offline_env() { cmd.env(key, value); }
    // 打包的 Python 不读用户环境里的 PYTHONPATH/PYTHONHOME，避免串到系统 Python 的包
    cmd.env_remove("PYTHONPATH").env_remove("PYTHONHOME");
    cmd.kill_on_drop(true);
    cmd
}

/// 运行一次工作进程，每条进度事件回调 on_event。成功退出且没有 error 事件才算完成。
pub async fn run<F>(program: &Path, args: &[String], cancel: &Cancel, on_event: F) -> AppResult<Outcome>
where F: FnMut(WorkerEvent) {
    run_connected(program, args, cancel, None, on_event).await
}

// Only a generation with an explicit provider selection gets a return pipe.
// The worker never receives URLs, access tokens or service credentials.
pub async fn run_connected<F>(program: &Path, args: &[String], cancel: &Cancel,
    services: Option<&crate::ai_service::Session>, mut on_event: F) -> AppResult<Outcome>
where
    F: FnMut(WorkerEvent),
{
    let mut cmd = command(program, args);
    if services.is_some() { cmd.stdin(std::process::Stdio::piped()); }
    let mut wrap = CommandWrap::from(cmd);
    #[cfg(unix)]
    { wrap.wrap(ProcessGroup::leader()); }
    #[cfg(windows)]
    { wrap.wrap(JobObject).wrap(CreationFlags(0x08000000)); }
    wrap.wrap(KillOnDrop);
    let mut child = wrap.spawn().map_err(|error| AppError::unavailable(format!("无法启动本地字幕处理进程：{error}")))?;
    let mut pipe = child.stdin().take();
    let stdout = child.stdout().take().ok_or_else(|| AppError::internal("字幕处理进程没有输出"))?;
    let mut stderr = child.stderr().take().ok_or_else(|| AppError::internal("字幕处理进程没有错误输出"))?;
    let stderr_task = tokio::spawn(async move {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8192];
        while let Ok(n) = stderr.read(&mut chunk).await {
            if n == 0 { break; }
            buffer.extend_from_slice(&chunk[..n]);
            if buffer.len() > 16000 { buffer.drain(..buffer.len() - 8000); }
        }
        String::from_utf8_lossy(&buffer).trim().chars().rev().take(4000).collect::<String>().chars().rev().collect::<String>()
    });

    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut failure: Option<String> = None;
    loop {
        line.clear();
        let read = tokio::select! {
            read = read_line_limited(&mut reader, &mut line) => read,
            _ = cancel.wait() => {
                let _ = Box::into_pin(child.kill()).await;
                let _ = child.wait().await;
                return Ok(Outcome::Cancelled);
            }
        };
        match read {
            Ok(0) => break,
            Ok(_) => {
                if let Some(payload) = line.strip_prefix(b"@ai ") {
                    let (Some(session), Some(stdin)) = (services, pipe.as_mut()) else {
                        failure = Some("未授权外部模型请求".into());
                        let _ = Box::into_pin(child.kill()).await;
                        break;
                    };
                    let exchange = async {
                        let data = serde_json::from_slice(payload)?;
                        let reply = match session.answer(data).await {
                            Ok(value) => value,
                            Err(error) => serde_json::json!({"error":error.message}),
                        };
                        let mut bytes = serde_json::to_vec(&reply)?;
                        bytes.push(b'\n');
                        stdin.write_all(&bytes).await?;
                        Ok::<_, AppError>(())
                    };
                    tokio::select! {
                        result = exchange => if let Err(error) = result {
                            failure = Some(error.message);
                            let _ = Box::into_pin(child.kill()).await;
                            break;
                        },
                        _ = cancel.wait() => {
                            let _ = Box::into_pin(child.kill()).await;
                            let _ = child.wait().await;
                            return Ok(Outcome::Cancelled);
                        }
                    }
                    continue;
                }
                let Ok(event) = serde_json::from_slice::<WorkerEvent>(&line) else { continue };
                if event.stage == "error" { failure = Some(event.detail); } else if event.stage != "complete" { on_event(event); }
            }
            Err(error) => {
                let _ = Box::into_pin(child.kill()).await;
                failure = Some(error.message);
                break;
            }
        }
    }
    let status = tokio::select! {
        status = child.wait() => status?,
        _ = cancel.wait() => {
            let _ = Box::into_pin(child.kill()).await;
            return Ok(Outcome::Cancelled);
        }
    };
    let stderr = stderr_task.await.unwrap_or_default();
    if cancel.is_cancelled() { return Ok(Outcome::Cancelled); }
    if status.success() && failure.is_none() { return Ok(Outcome::Finished); }
    Err(AppError::internal(failure.filter(|f| !f.is_empty()).unwrap_or_else(|| if stderr.is_empty() { "本地字幕处理进程已停止".into() } else { stderr })))
}

async fn read_line_limited<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R, line: &mut Vec<u8>) -> AppResult<usize> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() { return Ok(line.len()); }
        if let Some(position) = available.iter().position(|b| *b == b'\n') {
            line.extend_from_slice(&available[..position]);
            reader.consume(position + 1);
            if line.len() > MAX_LINE && (!line.starts_with(b"@ai ") || line.len() > 1_400_000) { return Err(AppError::internal("字幕处理进程返回内容过大")); }
            return Ok(line.len() + 1);
        }
        let n = available.len();
        line.extend_from_slice(available);
        reader.consume(n);
        if line.len() > MAX_LINE && (!line.starts_with(b"@ai ") || line.len() > 1_400_000) { return Err(AppError::internal("字幕处理进程返回内容过大")); }
    }
}

/// 跑一条短命令并取 stdout（ffprobe、--check、版本检测），超时即结束
pub async fn output(program: &Path, args: &[String], timeout_secs: u64, limit: usize) -> AppResult<Vec<u8>> {
    let mut cmd = command(program, args);
    #[cfg(windows)]
    { cmd.creation_flags(0x0800_0000); }
    let child = cmd.spawn().map_err(|error| AppError::unavailable(format!("无法启动 {}：{error}", program.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())))?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), child.wait_with_output()).await
        .map_err(|_| AppError::unavailable("本地工具响应超时"))??;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr).trim().chars().take(800).collect::<String>();
        return Err(AppError::unavailable(if message.is_empty() { "本地工具运行失败".into() } else { message }));
    }
    if result.stdout.len() > limit { return Err(AppError::internal("本地工具输出过大")); }
    Ok(result.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4().to_string(), "name": "a.mkv", "input": "source.mkv", "language": "en", "model": "gemma3:12b",
            "kind": "subtitles", "createdAt": "x", "state": "queued", "embedSubtitles": false,
            "embedded": { "track": 1, "companion": 2, "language": "en" }
        })).unwrap()
    }

    fn runtime() -> WorkerRuntime {
        WorkerRuntime { python: "py".into(), script: "/r/pipeline.py".into(), ffmpeg: "/r/ffmpeg".into(), ffprobe: "/r/ffprobe".into(),
            ocr_helper: Some("/r/vision-ocr".into()), whisper: "/m/w".into(), ollama: "http://127.0.0.1:11434".into(), device: "cpu".into() }
    }

    #[test]
    fn recognition_progress_forwards_one_row_without_a_full_transcript() {
        let input = serde_json::json!({
            "stage": "transcribing", "progress": 12, "detail": "已识别 1 句",
            "recognition": {"language": "ja", "segment": {
                "id": 0, "start": 0.1, "end": 1.5, "text": "朝",
                "words": [{"start": 0.2, "end": 1.3, "text": "朝"}]
            }},
            "transcript": {"segments": []}
        });
        let event: WorkerEvent = serde_json::from_value(input.clone()).unwrap();
        let output = serde_json::to_value(event).unwrap();
        assert_eq!(output["recognition"], input["recognition"]);
        assert!(output.get("transcript").is_none());
        assert!(output.get("translation").is_none());
    }

    #[test]
    fn arguments_match_the_worker_cli() {
        let job = job();
        let plan = RunPlan { kind: "embedded".into(), ..Default::default() };
        let args = worker_args(&job, &plan, Path::new("/v/id"), &runtime());
        let joined = args.join(" ");
        assert!(args[0].ends_with("pipeline.py"));
        assert!(joined.contains("--extract-subtitles --subtitle-track 1 --subtitle-language en --companion-track 2"));
        assert!(joined.contains("--ocr-helper /r/vision-ocr"));
        assert!(joined.ends_with("--no-subtitle-mux"));
        let retry = worker_args(&job, &RunPlan { kind: "retry".into(), retry_segment: Some(4), ..Default::default() }, Path::new("/v"), &runtime());
        assert!(retry.join(" ").contains("--retry-translations --segment-id 4"));
    }

    #[cfg(unix)]
    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("worker.sh");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn progress_events_are_parsed_and_errors_reported() {
        let dir = tempfile::tempdir().unwrap();
        let ok = script(dir.path(), r#"echo '{"stage":"transcribing","progress":30,"detail":"a"}'; echo 'not json'; echo '{"stage":"complete","progress":100,"detail":""}'"#);
        let mut events = Vec::new();
        let outcome = run(&ok, &[], &Cancel::default(), |e| events.push(e)).await.unwrap();
        assert!(matches!(outcome, Outcome::Finished));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "transcribing");
        let bad = script(dir.path(), r#"echo '{"stage":"error","progress":0,"detail":"模型缺失"}'; exit 1"#);
        let error = run(&bad, &[], &Cancel::default(), |_| {}).await.err().unwrap();
        assert_eq!(error.message, "模型缺失");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_kills_the_whole_process_tree() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("child.pid");
        // 子进程模拟 pipeline.py 启动的 ffmpeg：父进程被杀后它也必须结束
        let body = format!("sleep 30 & echo $! > '{}'; echo '{{\"stage\":\"extracting\",\"progress\":3,\"detail\":\"x\"}}'; wait", marker.display());
        let program = script(dir.path(), &body);
        let cancel = Cancel::default();
        let trigger = cancel.clone();
        let outcome = run(&program, &[], &cancel, move |_| trigger.cancel()).await.unwrap();
        assert!(matches!(outcome, Outcome::Cancelled));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let pid = std::fs::read_to_string(&marker).unwrap().trim().to_string();
        let alive = std::process::Command::new("kill").args(["-0", &pid]).status().unwrap().success();
        assert!(!alive, "grandchild {pid} survived cancel");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn oversized_lines_stop_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(dir.path(), "head -c 200000 /dev/zero | tr '\\0' 'a'; echo; sleep 5");
        let error = run(&program, &[], &Cancel::default(), |_| {}).await.err().unwrap();
        assert!(error.message.contains("过大"));
    }
}
