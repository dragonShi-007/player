//! Four independent profiles. Routes are ordered video ASR, lyrics ASR,
//! subtitle translation and lyrics translation. No route means local only.
use crate::{
    ai_credentials,
    error::{AppError, AppResult},
    paths::AppPaths,
    store::{read_json_file, write_atomic},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use zeroize::Zeroizing;

static EDIT: Mutex<()> = Mutex::new(());
const FILE: &str = "ai-services.json";
fn invalid() -> AppError {
    AppError::invalid("模型配置无效，请检查提供商、模型、地址及参数")
}
fn changed() -> AppError {
    AppError::busy("AI 服务配置已变化，请重新选择模型并提交任务")
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub kind: String,
    pub provider: String,
    pub model: String,
    pub base: String,
    pub region: String,
    pub workspace: String,
    pub timeout: u64,
    pub hints: Vec<String>,
    pub dialect: bool,
    pub speakers: bool,
    pub vocabulary_id: String,
    pub vocabulary: BTreeMap<String, u8>,
    pub context: String,
    pub temperature: f64,
    pub instruction: String,
}

impl Profile {
    fn speech(&self) -> bool {
        self.kind == "speech"
    }
    fn bailian(&self) -> bool {
        self.provider == "bailian"
    }
    fn endpoint(&self) -> AppResult<String> {
        if self.bailian() {
            if !matches!(self.region.as_str(), "cn-beijing" | "ap-southeast-1")
                || self.workspace.is_empty()
                || self.workspace.len() > 63
                || !self
                    .workspace
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            {
                return Err(AppError::invalid("请填写正确的百炼业务空间 ID 并选择地域"));
            }
            let path = if self.speech() {
                "/api/v1/services/aigc/multimodal-generation/generation"
            } else {
                "/compatible-mode/v1/chat/completions"
            };
            return Ok(format!(
                "https://{}.{}.maas.aliyuncs.com{path}",
                self.workspace, self.region
            ));
        }
        let mut url = url::Url::parse(&self.base).map_err(|_| invalid())?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if self.provider != "openai"
            || self.base.len() > 1024
            || !url.has_host()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.scheme() == "https" || local && url.scheme() == "http")
        {
            return Err(AppError::invalid(
                "请输入 HTTPS Base URL，不可包含凭据、查询或片段。本机回环地址可用 HTTP。",
            ));
        }
        let suffix = if self.speech() {
            "audio/transcriptions"
        } else {
            "chat/completions"
        };
        url.set_path(&format!("{}/{}", url.path().trim_end_matches('/'), suffix));
        Ok(url.to_string())
    }
    fn supports_hint(&self, code: &str) -> bool {
        const COMMON:&str="zh en ja ko vi th id ms tl hi ar fr de es pt ru it nl sv da fi no el pl cs hu ro bg hr sk";
        const EXTRA:&str="tr fa mr ml ne ky az ka hy sl sq et lv lt ca eu gl or dv as kmr tig fy ba be tt ia mhr tok";
        COMMON.split_whitespace().any(|v| v == code)
            || (self.model.contains("3.1") && EXTRA.split_whitespace().any(|v| v == code))
    }
    fn validate(&self) -> AppResult<()> {
        self.endpoint()?;
        if !matches!(self.kind.as_str(), "speech" | "translation")
            || self.name.trim().is_empty()
            || self.name.chars().count() > 60
            || self.model.is_empty()
            || self.model.len() > 200
            || self.model.contains(char::is_whitespace)
            || !(5..=600).contains(&self.timeout)
            || !(0.0..=2.0).contains(&self.temperature)
            || self.instruction.chars().count() > 1000
            || self.context.chars().count() > 400
            || self.hints.len() > 4
            || self
                .hints
                .iter()
                .any(|v| !(2..=3).contains(&v.len()) || !v.bytes().all(|b| b.is_ascii_lowercase()))
            || self.vocabulary_id.len() > 256
            || self.vocabulary.len() > 2000
            || self.vocabulary.values().filter(|&&w| w == 50).count() > 50
            || self
                .vocabulary
                .iter()
                .any(|(k, v)| k.trim().is_empty() || k.len() > 256 || !matches!(*v, 1..=5 | 50))
        {
            return Err(invalid());
        }
        if self.speech() && self.bailian() {
            if !matches!(
                self.model.as_str(),
                "qwen-audio-3.0-asr-flash" | "qwen-audio-3.1-asr-flash"
            ) {
                return Err(invalid());
            }
            if self.hints.iter().any(|code| !self.supports_hint(code)) {
                return Err(AppError::invalid(
                    "当前百炼模型不支持该语言提示，请检查语言代码或留空自动识别",
                ));
            }
            if (self.speakers || self.dialect) && !self.model.contains("3.1")
                || self.speakers && (self.dialect || !self.hints.is_empty())
            {
                return Err(AppError::invalid(
                    "说话人分离与方言保留、语言提示不能同时开启",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    id: String,
    profile: Profile,
    key: Option<String>,
}
impl Entry {
    fn account(&self) -> AppResult<Option<String>> {
        let endpoint = self.profile.endpoint()?;
        Ok(self
            .key
            .as_ref()
            .map(|k| format!("{k}-{:x}", Sha256::digest(endpoint))))
    }
}
#[derive(Serialize, Deserialize, Default)]
pub struct Settings {
    version: String,
    profiles: [Option<Entry>; 4],
    routes: [Option<usize>; 4],
}
#[derive(Deserialize)]
pub struct Draft {
    version: String,
    profiles: [Option<Profile>; 4],
    routes: [Option<usize>; 4],
}
impl Settings {
    pub fn load(paths: &AppPaths) -> AppResult<Self> {
        match read_json_file(&paths.data.join(FILE), 4 * 1024 * 1024)? {
            Some(data) => Ok(serde_json::from_value(data)?),
            None => Ok(Self::default()),
        }
    }
    pub fn view(&self) -> Value {
        let profiles: Vec<_> = self
            .profiles
            .iter()
            .map(|p| {
                p.as_ref()
                    .map(|e| json!({"profile":e.profile,"id":e.id,"keySet":e.key.is_some()}))
            })
            .collect();
        json!({"version":self.version,"profiles":profiles,"routes":self.routes})
    }
    fn entry(&self, i: usize) -> AppResult<&Entry> {
        self.profiles
            .get(i)
            .and_then(Option::as_ref)
            .ok_or_else(changed)
    }
    fn route(&self, i: usize) -> AppResult<&Entry> {
        let entry = self.entry(self.routes[i].ok_or_else(changed)?)?;
        if entry.profile.speech() != (i < 2) {
            return Err(invalid());
        }
        Ok(entry)
    }
    fn resolve(&self, role: usize, id: Option<&str>) -> AppResult<Option<Service>> {
        let Some(id) = id else { return Ok(None) };
        let entry = self.route(role)?;
        if entry.id != id {
            return Err(changed());
        }
        Service::new(entry).map(Some)
    }
    pub fn save(paths: &AppPaths, draft: Draft, keys: &[String; 4]) -> AppResult<Value> {
        let _edit = EDIT.lock().map_err(|_| changed())?;
        let old = Self::load(paths)?;
        if old.version != draft.version {
            return Err(changed());
        }
        let mut next = Self {
            version: uuid::Uuid::new_v4().to_string(),
            routes: draft.routes,
            ..Default::default()
        };
        let mut add = vec![];
        for (i, p) in draft.profiles.into_iter().enumerate() {
            let Some(profile) = p else { continue };
            profile.validate()?;
            let prior = old.profiles[i].as_ref();
            let key = keys[i].trim();
            let mut entry = Entry {
                id: uuid::Uuid::new_v4().to_string(),
                profile,
                key: None,
            };
            if !key.is_empty() {
                if key.len() > 2048 || !key.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err(AppError::invalid("API Key 格式无效"));
                }
                entry.key = Some(uuid::Uuid::new_v4().to_string());
                add.push((entry.account()?.unwrap(), key));
            } else if let Some(prev) = prior {
                if prev.key.is_some() && prev.profile.endpoint()? != entry.profile.endpoint()? {
                    return Err(AppError::invalid(
                        "服务地址变化，请重新输入该位置的 API Key 或先删除保存",
                    ));
                }
                entry.key = prev.key.clone();
                if prev.profile == entry.profile {
                    entry.id = prev.id.clone();
                }
            }
            if entry.key.is_none() && entry.profile.bailian() {
                return Err(AppError::invalid("百炼需要填写对应地域的 API Key"));
            }
            next.profiles[i] = Some(entry);
        }
        for i in 0..4 {
            if next.routes[i].is_some() {
                next.route(i)?;
            }
        }
        let bytes = serde_json::to_vec(&next)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(invalid());
        }
        let mut stored = vec![];
        let result = (|| {
            for (id, value) in &add {
                ai_credentials::save(id, value.as_bytes())?;
                stored.push(id);
            }
            write_atomic(&paths.data.join(FILE), &bytes)
        })();
        if let Err(error) = result {
            for id in stored {
                let _ = ai_credentials::delete(id);
            }
            return Err(error);
        }
        let mut view = next.view();
        for (i, prev) in old.profiles.iter().enumerate() {
            if let Some(prev) = prev {
                if let Some(id) = prev.account()? {
                    if next.profiles[i].as_ref().is_none_or(|e| e.key != prev.key)
                        && ai_credentials::delete(&id).is_err()
                    {
                        view["warning"] =
                            json!("配置已保存，旧密钥未能从系统凭据中删除，请手动检查。");
                    }
                }
            }
        }
        Ok(view)
    }
    pub fn test(&self, slot: usize, id: &str) -> AppResult<Service> {
        let entry = self.entry(slot)?;
        if entry.id != id {
            return Err(changed());
        }
        Service::new(entry)
    }
}

pub struct Session {
    speech: Option<Service>,
    translation: Option<Service>,
}
impl Session {
    pub fn new(
        paths: &AppPaths,
        lyrics: bool,
        speech: Option<&str>,
        translation: Option<&str>,
    ) -> AppResult<Self> {
        if speech.is_none() && translation.is_none() {
            return Ok(Self {
                speech: None,
                translation: None,
            });
        }
        let settings = Settings::load(paths)?;
        Ok(Self {
            speech: settings.resolve(lyrics as usize, speech)?,
            translation: settings.resolve(2 + lyrics as usize, translation)?,
        })
    }
    pub fn enabled(&self) -> bool {
        self.speech.is_some() || self.translation.is_some()
    }
    pub async fn answer(&self, data: Value) -> AppResult<Value> {
        match data["op"].as_str() {
            Some("speech") => self.speech.as_ref().ok_or_else(changed)?.call(data).await,
            Some("translation") => {
                self.translation
                    .as_ref()
                    .ok_or_else(changed)?
                    .call(data)
                    .await
            }
            _ => Err(invalid()),
        }
    }
}

pub struct Service {
    client: reqwest::Client,
    profile: Profile,
    key: Option<Zeroizing<Vec<u8>>>,
}
fn bad_response() -> AppError {
    AppError::unavailable("模型返回格式不匹配，请检查接口类型和模型名称")
}
fn network(e: reqwest::Error) -> AppError {
    AppError::unavailable(if e.is_timeout() {
        "模型请求超时，请检查服务或调大超时时间"
    } else {
        "无法连接模型服务，请检查地址、证书与网络"
    })
}
impl Service {
    fn new(entry: &Entry) -> AppResult<Self> {
        entry.profile.validate()?;
        let key = entry
            .account()?
            .map(|id| ai_credentials::get(&id))
            .transpose()?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(entry.profile.timeout))
            .build()
            .map_err(network)?;
        Ok(Self {
            client,
            profile: entry.profile.clone(),
            key,
        })
    }

    fn speech_request(
        &self,
        request: reqwest::RequestBuilder,
        data: &Value,
    ) -> AppResult<reqwest::RequestBuilder> {
        let p = &self.profile;
        let audio = data["audio"]
            .as_str()
            .filter(|s| s.len() <= 1_300_000)
            .ok_or_else(invalid)?;
        let language = data["language"]
            .as_str()
            .filter(|c| (2..=3).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase()));
        if p.bailian() {
            let mut messages = vec![];
            if !p.context.is_empty() {
                messages.push(
                    json!({"role":"user","content":[{"type":"input_text","text":p.context}]}),
                );
                messages.push(
                    json!({"role":"assistant","content":[{"type":"text","text":"已记录。"}]}),
                );
            }
            messages.push(json!({"role":"user","content":[{"type":"input_audio","input_audio":{"data":format!("data:audio/wav;base64,{audio}")}}]}));
            let mut params = json!({"format":"wav","sample_rate":"16000"});
            if p.speakers {
                params["speaker_diarization_enabled"] = json!(true);
            } else {
                if p.dialect {
                    params["keep_dialect"] = json!(true);
                }
                if !p.hints.is_empty() {
                    params["language_hints"] = json!(p.hints);
                } else if let Some(code) = language.filter(|v| p.supports_hint(v)) {
                    params["language_hints"] = json!([code]);
                }
            }
            if !p.vocabulary_id.is_empty() {
                params["vocabulary_id"] = json!(p.vocabulary_id);
            }
            if !p.vocabulary.is_empty() {
                params["vocabulary"] = json!(p.vocabulary);
            }
            return Ok(request.header("X-DashScope-SSE", "disable").json(
                &json!({"model":p.model,"input":{"messages":messages},"parameters":params}),
            ));
        }
        // Use a constant upload name, never the local media path.
        let boundary = uuid::Uuid::new_v4().simple().to_string();
        let mut body = Vec::new();
        let mut field = |name: &str, value: &str| {
            body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes())
        };
        field("model", &p.model);
        field("response_format", "verbose_json");
        field("timestamp_granularities[]", "segment");
        field("timestamp_granularities[]", "word");
        if let Some(lang) = language {
            field("language", lang);
        }
        if !p.context.is_empty() {
            field("prompt", &p.context);
        }
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
        body.extend(STANDARD.decode(audio).map_err(|_| invalid())?);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        Ok(request
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body))
    }

    fn request(&self, data: &Value) -> AppResult<reqwest::RequestBuilder> {
        let p = &self.profile;
        let mut req = self.client.post(p.endpoint()?);
        if let Some(key) = &self.key {
            req = req.bearer_auth(std::str::from_utf8(key).map_err(|_| invalid())?);
        }
        if p.speech() {
            return self.speech_request(req, data);
        }
        let prompt = data["prompt"]
            .as_str()
            .filter(|s| s.len() <= 64000)
            .ok_or_else(invalid)?;
        let system = format!(
            "Translate subtitles into Simplified Chinese. Return only JSON with key zh. {}",
            p.instruction
        );
        let mut body = json!({"model":p.model,"temperature":p.temperature,"stream":false,"messages":[
            {"role":"system","content":system},{"role":"user","content":prompt}]});
        if p.bailian() {
            body["enable_thinking"] = json!(false);
        }
        Ok(req.json(&body))
    }

    async fn call(&self, data: Value) -> AppResult<Value> {
        let mut response = self.request(&data)?.send().await.map_err(network)?;
        if !response.status().is_success() {
            let message = match response.status().as_u16() {
                401 | 403 => "密钥、地域或模型权限不正确",
                429 => "请求过多或额度不足",
                400 | 404 | 422 => "请检查服务地址、模型名称和参数",
                413 => "音频片段超过服务限制",
                _ => "服务未完成请求",
            };
            return Err(AppError::unavailable(format!(
                "模型服务 HTTP {}，{message}",
                response.status().as_u16()
            )));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
                return Err(bad_response());
            }
            bytes.extend_from_slice(&chunk);
        }
        let result: Value = serde_json::from_slice(&bytes).map_err(|_| bad_response())?;
        if self.profile.speech() {
            if self.profile.bailian() {
                let output = &result["output"];
                if !output["sentence"].is_object()
                    && !output["sentences"].is_array()
                    && !output["text"].is_string()
                {
                    return Err(bad_response());
                }
                Ok(json!({"output":output}))
            } else if result["segments"].is_array() || result["words"].is_array() {
                Ok(
                    json!({"segments":result["segments"],"words":result["words"],"language":result["language"],"text":result["text"]}),
                )
            } else {
                Err(AppError::invalid("语音服务需要支持 verbose_json 和时间戳"))
            }
        } else {
            let choice = &result["choices"][0];
            let text = choice["message"]["content"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(bad_response)?;
            Ok(json!({"message":{"content":text},"done_reason":choice["finish_reason"]}))
        }
    }
    pub async fn probe(&self) -> AppResult<()> {
        if self.profile.speech() {
            let mut wav = b"RIFF".to_vec();
            wav.extend(32036_u32.to_le_bytes());
            wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data");
            wav.extend(32000_u32.to_le_bytes());
            wav.resize(32044, 0);
            self.call(json!({"audio":STANDARD.encode(wav)})).await?;
        } else {
            self.call(json!({"prompt":"Translate 'Hello' and return JSON with a zh field."}))
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech() -> Profile {
        Profile {
            name: "ASR".into(),
            kind: "speech".into(),
            provider: "bailian".into(),
            model: "qwen-audio-3.1-asr-flash".into(),
            region: "cn-beijing".into(),
            workspace: "test-workspace".into(),
            timeout: 60,
            ..Default::default()
        }
    }
    #[test]
    fn bailian_matches_http_contract_and_does_not_forward_local_paths() {
        let mut profile = speech();
        profile.hints = vec!["zh".into(), "en".into()];
        profile.context = "DaoWave".into();
        profile.vocabulary.insert("播客".into(), 5);
        profile.dialect = true;
        let e = Entry {
            id: "test".into(),
            profile,
            key: None,
        };
        let req = Service::new(&e)
            .unwrap()
            .request(&json!({"language":"mixed","path":"/secret","audio":"AAAA"}))
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(req.url().as_str(),"https://test-workspace.cn-beijing.maas.aliyuncs.com/api/v1/services/aigc/multimodal-generation/generation");
        assert_eq!(req.headers()["X-DashScope-SSE"], "disable");
        let body: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(
            body["input"]["messages"][2]["content"][0]["input_audio"]["data"],
            "data:audio/wav;base64,AAAA"
        );
        assert_eq!(
            body["parameters"],
            json!({"format":"wav","sample_rate":"16000","keep_dialect":true,"language_hints":["zh","en"],"vocabulary":{"播客":5}})
        );
        assert!(!body.to_string().contains("secret"));
        let mut profile = e.profile;
        profile.speakers = true;
        assert!(profile.validate().is_err());
        profile.dialect = false;
        profile.hints.clear();
        profile.region = "ap-southeast-1".into();
        let e = Entry {
            id: "test".into(),
            profile,
            key: None,
        };
        let req = Service::new(&e)
            .unwrap()
            .request(&json!({"language":"en","audio":"AAAA"}))
            .unwrap()
            .build()
            .unwrap();
        let body: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(body["parameters"]["speaker_diarization_enabled"], true);
        assert!(body["parameters"].get("language_hints").is_none());
        assert!(req
            .url()
            .as_str()
            .contains(".ap-southeast-1.maas.aliyuncs.com/"));
    }

    #[test]
    fn route_and_endpoint_changes_cannot_reuse_old_authorizations() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::new(dir.path().into(), dir.path().join("runtime"));
        let p = Profile {
            provider: "openai".into(),
            base: "http://127.0.0.1:8000/v1".into(),
            ..speech()
        };
        let mut draft = Draft {
            profiles: [Some(p), None, None, None],
            routes: [Some(0), Some(0), None, None],
            version: String::new(),
        };
        let keys = Default::default();
        let data = Settings::save(&paths, draft, &keys).unwrap();
        let id = data["profiles"][0]["id"].as_str();
        assert!(Session::new(&paths, true, id, None).is_ok());
        assert!(Session::new(&paths, false, None, id).is_err());
        let mut p = Settings::load(&paths)
            .unwrap()
            .entry(0)
            .unwrap()
            .profile
            .clone();
        p.base = "http://127.0.0.1:8001/v1".into();
        draft = Draft {
            profiles: [Some(p.clone()), None, None, None],
            routes: [Some(0), None, None, None],
            version: data["version"].as_str().unwrap().into(),
        };
        Settings::save(&paths, draft, &keys).unwrap();
        assert!(Session::new(&paths, false, id, None).is_err());
        for bad in [
            "http://example.com",
            "https://example.com?key=foo",
            "https://user@example.com",
            "file:///tmp/foo",
        ] {
            p.base = bad.into();
            assert!(p.validate().is_err());
        }
        let mut e = Entry {
            id: "id".into(),
            profile: speech(),
            key: Some("reference".into()),
        };
        let account = e.account().unwrap();
        e.profile.workspace = "different".into();
        assert_ne!(account, e.account().unwrap());
    }

    #[test]
    fn profile_view_does_not_expose_key_reference_or_accept_bad_slots() {
        let mut cfg = Settings::default();
        cfg.profiles[2] = Some(Entry {
            id: "tag".into(),
            profile: speech(),
            key: Some("private-reference".into()),
        });
        cfg.routes = [Some(2), Some(8), Some(2), None];
        let view = cfg.view();
        assert_eq!(view["profiles"][2]["keySet"], true);
        assert!(!view.to_string().contains("private-reference"));
        assert!(cfg.route(0).is_ok());
        assert!(cfg.route(1).is_err());
        assert!(cfg.route(2).is_err());
    }
}
