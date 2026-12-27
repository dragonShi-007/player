//! 所有磁盘位置都从这里取。
//! 数据（视频、模型、自带 Ollama、配置）在系统的应用本地数据目录；
//! 可执行文件（Python、FFmpeg、OCR 助手）和工作脚本只从安装包的 runtime 资源目录取，前端不能指定。
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data: PathBuf,
    pub runtime: PathBuf,
}

impl AppPaths {
    pub fn new(data: PathBuf, runtime: PathBuf) -> Self {
        Self { data, runtime }
    }

    pub fn videos(&self) -> PathBuf { self.data.join("videos") }
    pub fn index(&self) -> PathBuf { self.videos().join("index.json") }
    pub fn music(&self) -> PathBuf { self.data.join("music") }
    pub fn music_index(&self) -> PathBuf { self.music().join("library.json") }
    pub fn config(&self) -> PathBuf { self.data.join("config.json") }
    pub fn models(&self) -> PathBuf { self.data.join("models") }
    pub fn whisper(&self, size: &str) -> PathBuf { self.models().join(format!("faster-whisper-{size}")) }
    pub fn ollama_home(&self) -> PathBuf { self.data.join("ollama") }
    pub fn downloads(&self) -> PathBuf { self.data.join("downloads") }
    pub fn job(&self, id: &str) -> PathBuf { self.videos().join(id) }

    pub fn python(&self) -> PathBuf {
        if cfg!(windows) { self.runtime.join("python").join("python.exe") } else { self.runtime.join("python").join("bin").join("python3") }
    }
    pub fn ffmpeg(&self) -> PathBuf { self.runtime.join("ffmpeg").join(exe("ffmpeg")) }
    pub fn ffprobe(&self) -> PathBuf { self.runtime.join("ffmpeg").join(exe("ffprobe")) }
    pub fn vlc(&self) -> PathBuf {
        if cfg!(debug_assertions) {
            let development = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime/vlc");
            let library = if cfg!(windows) { "libvlc.dll" } else { "lib/libvlc.dylib" };
            if development.join(library).is_file() { return development; }
        }
        self.runtime.join("vlc")
    }
    pub fn worker(&self) -> PathBuf { self.runtime.join("worker").join("pipeline.py") }
    /// macOS 上构建时把 ocr.swift 编译成的 Vision OCR 助手；Windows 没有
    pub fn ocr_helper(&self) -> Option<PathBuf> {
        let path = self.runtime.join("bin").join("vision-ocr");
        (cfg!(target_os = "macos") && path.is_file()).then_some(path)
    }
}

pub fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// 在 PATH（加上常见安装位置）里找可执行文件。Windows 上按 PATHEXT 补扩展名。
pub fn which(name: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(extra.iter().cloned());
    let candidates: Vec<String> = if cfg!(windows) {
        let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into());
        exts.split(';').filter(|e| !e.is_empty()).map(|e| format!("{name}{}", e.to_ascii_lowercase())).collect()
    } else {
        vec![name.to_string()]
    };
    dirs.iter().flat_map(|dir| candidates.iter().map(move |c| dir.join(c))).find(|p| is_executable(p))
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if !meta.is_file() { return false; }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    { true }
}

/// 任务 id 必须是 UUIDv4，防止通过 id 拼出任务目录之外的路径
pub fn valid_job_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).map(|u| u.get_version_num() == 4 && u.hyphenated().to_string() == id).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_ids_must_be_canonical_uuid_v4() {
        assert!(valid_job_id(&uuid::Uuid::new_v4().to_string()));
        assert!(!valid_job_id("../etc"));
        assert!(!valid_job_id("00000000-0000-1000-8000-000000000000"));
        assert!(!valid_job_id(&uuid::Uuid::new_v4().to_string().to_uppercase()));
    }
}
