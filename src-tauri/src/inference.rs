//! Take a fresh memory snapshot for each background job. The player keeps a core.
use crate::error::{AppError, AppResult};
use crate::store::{read_json_file, write_atomic};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const GIB: u64 = 1 << 30;
const APPLE_SILICON: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
const WEIGHTS: [&str; 2] = ["weights.safetensors", "weights.npz"];

fn limits(total: u64, available: u64, cores: usize) -> Value {
    let (tier, cap, batch) = if total < 24 * GIB || available < 10 * GIB {
        ("compact", 4, 128)
    } else if total < 48 * GIB || available < 20 * GIB {
        ("balanced", 6, 256)
    } else {
        ("large", 10, 512)
    };
    json!({
        "tier": tier, "threads": cores.saturating_sub(1).clamp(1, cap), "batch": batch,
        "totalGiB": total.div_ceil(GIB), "availableGiB": available / GIB,
        "parallelEligible": total >= 32 * GIB && available >= 16 * GIB,
        "windows": cfg!(windows), "appleSilicon": APPLE_SILICON
    })
}

pub fn profile() -> Value {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let cores = std::thread::available_parallelism().map_or(4, |v| v.get());
    limits(system.total_memory(), system.available_memory(), cores)
}

fn complete(path: &Path) -> bool {
    let present = |name: &str| {
        path.join(name)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    };
    path.is_absolute() && present("config.json") && WEIGHTS.into_iter().any(present)
}

pub fn save_mlx(base: &Path, choice: Option<PathBuf>) -> AppResult<()> {
    if choice.as_deref().is_some_and(|p| !complete(p)) {
        return Err(AppError::invalid(
            "请选择包含 config.json 和 weights.safetensors 或 weights.npz 的本地 MLX Whisper 目录",
        ));
    }
    write_atomic(&base.join("mlx-model.json"), &serde_json::to_vec(&choice)?)
}

pub fn mlx_directory(base: &Path) -> Option<PathBuf> {
    if !APPLE_SILICON {
        return None;
    }
    let value = read_json_file(&base.join("mlx-model.json"), 64 * 1024).ok()??;
    serde_json::from_value::<PathBuf>(value)
        .ok()
        .filter(|p| complete(p))
}

pub fn write_plan(directory: &Path, cpu_only: bool, mlx: Option<PathBuf>) -> AppResult<()> {
    let mut plan = profile();
    plan["cpuOnly"] = json!(cpu_only);
    if !cpu_only && APPLE_SILICON {
        plan["mlxModel"] = json!(mlx);
    }
    write_atomic(
        &directory.join("inference.json"),
        &serde_json::to_vec(&plan)?,
    )
}

#[derive(Default)]
pub struct PlaybackLoad {
    playing: bool,
    pub busy: bool,
    pub stressed: bool,
    marker: Option<PathBuf>,
}

impl PlaybackLoad {
    pub fn active(&self) -> bool {
        self.playing
    }

    pub fn detach(&mut self) {
        self.marker = None;
    }
    pub fn update(&mut self, playing: bool) -> AppResult<()> {
        self.playing = playing;
        if let Some(file) = self
            .marker
            .as_ref()
            .filter(|p| p.parent().is_some_and(Path::is_dir))
        {
            if playing {
                let level = if self.stressed {
                    "protect"
                } else if self.busy {
                    "busy"
                } else {
                    ""
                };
                std::fs::write(file, level)?;
            } else if file.try_exists()? {
                std::fs::remove_file(file)?;
            }
        }
        Ok(())
    }
}

pub fn schedule(directory: &Path, load: &std::sync::Mutex<PlaybackLoad>) -> AppResult<()> {
    let file = directory.join("inference.json");
    let mut plan =
        read_json_file(&file, 65536)?.ok_or_else(|| AppError::internal("推理配置不可用"))?;
    let mut guard = load.lock().unwrap();
    let playing = guard.playing;
    let threads = plan["threads"].as_u64().unwrap_or(1);
    if playing {
        plan["threads"] = json!(if guard.busy {
            1
        } else {
            threads.div_ceil(2).clamp(1, 4)
        });
        plan["batch"] = json!(128);
    }
    write_atomic(&file, &serde_json::to_vec(&plan)?)?;
    guard.marker = Some(directory.join(".playing"));
    guard.update(playing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_changes_are_visible_to_running_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inference.json");
        let marker = dir.path().join(".playing");
        let load = std::sync::Mutex::new(PlaybackLoad::default());
        for playing in [false, true] {
            let plan = limits(32 * GIB, 24 * GIB, 12);
            write_atomic(&file, &serde_json::to_vec(&plan).unwrap()).unwrap();
            load.lock().unwrap().update(playing).unwrap();
            schedule(dir.path(), &load).unwrap();
            let result = read_json_file(&file, 4096).unwrap().unwrap();
            assert_eq!(marker.exists(), playing);
            if playing {
                assert_eq!(result["threads"], 3);
                assert_eq!(result["batch"], 128);
            } else {
                assert_eq!(result, plan);
            }
        }
        load.lock().unwrap().busy = true;
        schedule(dir.path(), &load).unwrap();
        assert_eq!(std::fs::read(&marker).unwrap(), b"busy");
        assert_eq!(read_json_file(&file, 65536).unwrap().unwrap()["threads"], 1);
        load.lock().unwrap().update(false).unwrap();
        assert!(!marker.exists());
    }

    #[test]
    fn memory_pressure_reduces_parallelism_even_on_large_machines() {
        assert_eq!(limits(32 * GIB, 16 * GIB, 12)["parallelEligible"], true);
        assert_eq!(
            limits(32 * GIB - 1, 18 * GIB, 12)["parallelEligible"],
            false
        );
        assert_eq!(
            limits(64 * GIB, 16 * GIB - 1, 12)["parallelEligible"],
            false
        );
        assert_eq!(limits(16 * GIB, 12 * GIB, 12)["threads"], 4);
        assert_eq!(limits(32 * GIB, 16 * GIB, 12)["threads"], 6);
        assert_eq!(limits(64 * GIB, 32 * GIB, 12)["threads"], 10);
        assert_eq!(limits(64 * GIB, 8 * GIB, 12)["batch"], 128);
        assert_eq!(limits(32 * GIB, 15 * GIB, 4)["threads"], 3);
        assert_eq!(limits(0, 0, 1)["threads"], 1);
    }

    #[test]
    fn local_weights_required_and_cpu_override_omits_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        std::fs::write(path.join("config.json"), "{}").unwrap();
        assert!(save_mlx(path, Some(path.into())).is_err());
        std::fs::write(path.join("weights.safetensors"), "weights").unwrap();
        save_mlx(path, Some(path.into())).unwrap();
        write_plan(path, true, Some(path.into())).unwrap();
        let plan = read_json_file(&path.join("inference.json"), 4096)
            .unwrap()
            .unwrap();
        assert_eq!(plan["cpuOnly"], true);
        assert!(plan["mlxModel"].is_null());
        save_mlx(path, None).unwrap();
        assert!(mlx_directory(path).is_none());
    }
}
