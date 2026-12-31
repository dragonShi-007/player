//! Only the three shipped weights can be installed or removed here. External
//! MLX bindings are references and are never a deletion target.
use crate::{paths::AppPaths, *};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const VOCALS: &str = "UVR-MDX-NET-Voc_FT.onnx";
const VOCALS_SIZE: u64 = 66_762_490;
pub const GEMMA: &str = "gemma-3-12b-it-Q5_K_M.gguf";
const SPEECH: &[&str] = &[
    "model.bin",
    "tokenizer.json",
    "config.json",
    "vocabulary.json",
];

fn weight(id: &str) -> AppResult<&'static str> {
    match id {
        "whisper" => Ok("model.bin"),
        "gemma" => Ok(GEMMA),
        "vocals" => Ok(VOCALS),
        _ => Err(AppError::invalid("未知模型")),
    }
}
fn bytes(path: &Path) -> u64 {
    path.symlink_metadata()
        .ok()
        .filter(|m| m.is_file())
        .map_or(0, |m| m.len())
}
pub fn status(paths: &AppPaths) -> Value {
    let base = paths.models();
    let dir = base.join("learning-v1");
    let pack: Value =
        serde_json::from_str(include_str!("../../../worker/model-pack.json")).unwrap();
    let ready = store::read_json_file(&dir.join("ready"), 4096)
        .ok()
        .flatten()
        .unwrap_or_default();
    let usage = store::read_json_file(&dir.join("last-usage.json"), 4096)
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut status = json!({"engine":ai::program(paths).is_file(),"profile":inference::profile(),"usage":usage,
        "mlx":inference::mlx_directory(&base)});
    let mut inventory = vec![];
    for (id, expected) in [
        ("whisper", pack[0]["size"].as_u64().unwrap()),
        ("gemma", pack[1]["size"].as_u64().unwrap()),
        ("vocals", VOCALS_SIZE),
    ] {
        let name = weight(id).unwrap();
        let size = bytes(&dir.join(name));
        let partial = bytes(&dir.join(format!("{name}.part")));
        let available = size == expected
            && (id == "vocals" || ready[name] == size)
            && (id != "whisper"
                || SPEECH
                    .iter()
                    .all(|k| bytes(&dir.join(k)) > 0 && ready[*k] == bytes(&dir.join(k))));
        status[id] = json!(available);
        inventory.push(json!({"id":id,"bytes":size+partial,"expected":expected,"ready":available}));
    }
    status["inventory"] = json!(inventory);
    status
}

fn directory(paths: &AppPaths) -> AppResult<PathBuf> {
    let base = paths.models();
    let dir = base.join("learning-v1");
    for p in [&base, &dir] {
        if !p.try_exists()? {
            fs::create_dir(p)?;
        }
        if !p.symlink_metadata()?.is_dir() {
            return Err(AppError::invalid("模型目录无效"));
        }
    }
    Ok(dir)
}
pub fn remove(paths: &AppPaths, id: &str) -> AppResult<()> {
    let name = weight(id)?;
    let dir = directory(paths)?;
    let files = [dir.join(name), dir.join(format!("{name}.part"))];
    for f in &files {
        if f.try_exists()? && !f.symlink_metadata()?.is_file() {
            return Err(AppError::invalid("模型文件无效"));
        }
    }
    for f in files {
        if f.try_exists()? {
            fs::remove_file(f)?
        }
    }
    if id != "vocals" {
        let file = dir.join("ready");
        if let Some(mut ready) = store::read_json_file(&file, 4096)? {
            if let Some(entries) = ready.as_object_mut() {
                entries.remove(name);
                store::write_atomic(&file, &serde_json::to_vec(&ready)?)?;
            }
        }
    }
    Ok(())
}

pub fn install_args(paths: &AppPaths, id: &str, options: &Value) -> AppResult<Vec<String>> {
    let name = weight(id)?;
    let dir = directory(paths)?;
    let local = match &options["offline"] {
        Value::Null => None,
        Value::String(path) => Some(Path::new(path)),
        _ => return Err(AppError::invalid("离线模型目录无效，不会联网下载")),
    };
    let provider = match (id, local, options["mirror"].as_str()) {
        ("vocals", Some(_), _) => "vocals-offline",
        ("vocals", None, _) => "vocals",
        (_, Some(_), _) => "offline",
        (_, None, Some(mode @ ("china" | "official" | "auto"))) => mode,
        _ => "auto",
    };
    let mut args = vec![
        "--install".into(),
        provider.into(),
        "--directory".into(),
        dir.display().to_string(),
    ];
    if id != "vocals" {
        args.extend(["--install-only".into(), id.into()])
    }
    if let Some(folder) = local {
        if !folder.is_absolute() || !folder.is_dir() || bytes(&folder.join(name)) == 0 {
            return Err(AppError::invalid(format!("请选择包含 {name} 的目录")));
        }
        args.extend(["--offline-dir".into(), folder.display().to_string()]);
    }
    for f in [
        name,
        &format!("{name}.part"),
        "ready",
        "ready.tmp",
        "config.json.tmp",
        "tokenizer.json.tmp",
        "vocabulary.json.tmp",
        "preprocessor_config.json.tmp",
    ] {
        if dir.join(f).symlink_metadata().is_ok_and(|m| !m.is_file()) {
            return Err(AppError::invalid("模型目录中有异常文件，请检查后重试"));
        }
    }
    Ok(args)
}

pub fn language(options: &Value) -> AppResult<&str> {
    match options["language"].as_str().unwrap_or("mixed") {
        lang @ ("auto" | "mixed" | "zh" | "yue" | "en" | "ja" | "ko" | "fr" | "de" | "it"
        | "es" | "pt" | "ru" | "th" | "vi" | "ar" | "hi") => Ok(lang),
        _ => Err(AppError::invalid("不支持的识别语言")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installation_arguments_do_not_include_media_or_fallback_from_offline() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().into(), temp.path().into());
        let args = install_args(
            &paths,
            "whisper",
            &json!({"mirror":"china",
            "input":"/private/movie.mp4","token":"secret","segments":[{"text":"dialogue"}]}),
        )
        .unwrap();
        assert_eq!(
            args,
            vec![
                "--install",
                "china",
                "--directory",
                paths.models().join("learning-v1").to_str().unwrap(),
                "--install-only",
                "whisper"
            ]
        );
        for invalid in [json!(true), json!("missing"), json!("")] {
            assert!(install_args(&paths, "whisper", &json!({"offline":invalid})).is_err());
        }
    }
    #[test]
    fn only_owned_weight_and_partial_are_removed() {
        let temp = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(temp.path().into(), temp.path().into());
        let dir = directory(&paths).unwrap();
        fs::write(dir.join(VOCALS), b"installed").unwrap();
        fs::write(dir.join(format!("{VOCALS}.part")), b"partial").unwrap();
        fs::write(dir.join(GEMMA), b"other").unwrap();
        assert!(remove(&paths, "../gemma").is_err());
        assert!(install_args(&paths, "vocals", &json!({"offline":dir}))
            .unwrap()
            .contains(&"vocals-offline".to_owned()));
        remove(&paths, "vocals").unwrap();
        assert_eq!(bytes(&dir.join(GEMMA)), 5);
        assert_eq!(status(&paths)["inventory"][2]["bytes"], 0);
        assert!(language(&json!({"language":"invalid"})).is_err());
    }
}
