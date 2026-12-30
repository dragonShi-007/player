//! The optional recognizer stays in the folder selected by the user. The WebView
//! only chooses a language and never supplies an arbitrary model path to the engine.
use crate::error::{AppError, AppResult};
use crate::store::{read_json_file, write_atomic};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn valid_language(code: &str) -> bool {
    let languages: Value =
        serde_json::from_str(include_str!("../../src/learning/lyrics-languages.json"))
            .expect("invalid lyrics languages");
    languages[code].is_string()
}

#[derive(Serialize, Deserialize)]
pub struct LyricsModel {
    language: String,
    pub(crate) directory: PathBuf,
}

impl LyricsModel {
    fn available(&self) -> bool {
        let exists = |name: &str| {
            self.directory
                .join(name)
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
        };
        self.directory.is_absolute()
            && ["model.bin", "config.json", "tokenizer.json"]
                .iter()
                .all(|name| exists(name))
            && (exists("vocabulary.json") || exists("vocabulary.txt"))
    }

    pub fn info(&self) -> Value {
        json!({
            "language": self.language,
            "bytes": self.directory.join("model.bin").metadata().ok().map(|m| m.len()),
            "name": self.directory.file_name().unwrap_or_default().to_string_lossy(),
            "available": self.available()
        })
    }

    pub fn save(base: &Path, choice: Option<(String, PathBuf)>) -> AppResult<()> {
        let model = choice.map(|(language, directory)| Self {
            language,
            directory,
        });
        if let Some(model) = &model {
            if !valid_language(&model.language) || !model.available() {
                return Err(AppError::invalid(
                    "请选择完整的本地 faster-whisper 模型目录，需包含模型、配置、分词器和词表",
                ));
            }
        }
        write_atomic(
            &base.join("lyrics-model.json"),
            &serde_json::to_vec(&model)?,
        )
    }

    pub fn load(base: &Path) -> Option<Self> {
        let value = read_json_file(&base.join("lyrics-model.json"), 64 * 1024).ok()??;
        let model: Self = serde_json::from_value(value).ok()?;
        valid_language(&model.language).then_some(model)
    }

    pub fn append_args(&self, args: &mut Vec<String>, requested: &str) {
        if (requested == "auto" || requested == "mixed" || requested == self.language) && self.available() {
            args.extend([
                "--lyrics-model".into(),
                self.directory.display().to_string(),
                "--lyrics-language".into(),
                self.language.clone(),
            ]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specialist_only_applies_to_auto_or_target_and_never_removes_user_files() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let directory = base.join("本地 模型");
        std::fs::create_dir(&directory).unwrap();
        let bind =
            |language: &str| LyricsModel::save(base, Some((language.into(), directory.clone())));
        assert!(bind("ja").is_err());
        for name in [
            "config.json",
            "tokenizer.json",
            "model.bin",
            "vocabulary.txt",
        ] {
            std::fs::write(directory.join(name), b"fixture").unwrap();
        }
        assert!(bind("auto").is_err());
        bind("ja").unwrap();
        let model = LyricsModel::load(base).unwrap();
        assert_eq!(model.info()["name"], "本地 模型");
        for code in ["auto", "ja", "en"] {
            let mut args = vec![];
            model.append_args(&mut args, code);
            assert_eq!(args.len(), if code == "en" { 0 } else { 4 });
        }
        std::fs::remove_file(directory.join("config.json")).unwrap();
        let mut args = vec![];
        model.append_args(&mut args, "auto");
        assert!(args.is_empty());
        LyricsModel::save(base, None).unwrap();
        assert!(LyricsModel::load(base).is_none());
        assert!(directory.join("model.bin").exists());
    }
}
