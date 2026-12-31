//! Per-task bounded preview. A session must match both the original path
//! and audio track. Preview text is never written to the library journal.
use crate::{ai::Source, worker::WorkerEvent, *};
#[derive(Default)]
pub struct Stream {
    owner: Option<Source>,
    id: String,
    translating: bool,
    rows: Vec<Value>,
    bytes: usize,
}
impl Stream {
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    pub fn push(&mut self, source: &Source, event: &WorkerEvent) -> bool {
        if matches!(event.stage.as_str(), "recognition-reset" | "extracted") {
            self.clear();
            return true;
        }
        let (row, translation) = if let Some(preview) = &event.recognition {
            let row = &preview.segment;
            (
                json!({"id":row["id"],"start":row["start"],"end":row["end"],"text":row["text"]}),
                false,
            )
        } else if let Some(t) = &event.translation {
            (
                json!({"id":t.id,"zh":t.zh,"translationStatus":t.translation_status}),
                event.stage != "translation-preview",
            )
        } else {
            return false;
        };
        if self.owner.is_none() || self.translating != translation {
            self.clear();
            self.owner = Some(source.clone());
            self.id = uuid::Uuid::new_v4().to_string();
            self.translating = translation;
        }
        // Each of the 30k cues may have both an original and a translation.
        let bytes = row.to_string().len();
        if self.rows.len() >= 60000 || self.bytes + bytes > 16 << 20 {
            return false;
        }
        self.bytes += bytes;
        self.rows.push(row);
        true
    }
    pub fn read(&self, source: &Source, req: &Value) -> Option<Value> {
        let owner = self.owner.as_ref()?;
        if owner.path != source.path || owner.track != source.track {
            return None;
        }
        let offset = req["cursor"].as_u64().unwrap_or(0) as usize;
        let continuing = req["stream"] == self.id && offset <= self.rows.len();
        let start = if continuing { offset } else { 0 };
        Some(
            json!({"stream":self.id,"cursor":self.rows.len(),"reset":!continuing,
            "translating":self.translating,"changes":&self.rows[start..]}),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deltas_are_bound_to_song_and_audio_track_and_reset_on_fallback() {
        let mut stream = Stream::default();
        let mut source = Source {
            path: "film.mkv".into(),
            track: Some(0),
            folder: None,
        };
        let event = |n| {
            serde_json::from_value(json!({"stage":"transcribing","recognition":{"language":"en","segment":{"id":n,"text":"A","start":n,"end":n+1}}})).unwrap()
        };
        stream.push(&source, &event(0));
        let first = stream.read(&source, &json!({})).unwrap();
        assert_eq!(first["changes"][0]["text"], "A");
        stream.push(&source, &event(1));
        let next = stream.read(&source, &first).unwrap();
        assert_eq!(next["changes"].as_array().unwrap().len(), 1);
        assert_eq!(next["changes"][0]["id"], 1);
        let translated = serde_json::from_value(json!({"stage":"translation-preview",
             "translation":{"id":0,"zh":"甲","translationStatus":"translated","translationError":""}})).unwrap();
        stream.push(&source, &translated);
        stream.push(&source, &event(2));
        let both = stream.read(&source, &next).unwrap();
        assert_eq!(both["reset"], false);
        assert_eq!(both["translating"], false);
        assert_eq!(both["changes"][0]["zh"], "甲");
        assert_eq!(both["changes"][1]["id"], 2);
        assert_eq!(stream.read(&source, &json!({})).unwrap()["cursor"], 4);
        source.track = Some(1);
        assert!(stream.read(&source, &next).is_none());
        source.track = Some(0);
        stream.push(
            &source,
            &serde_json::from_value(json!({"stage":"recognition-reset"})).unwrap(),
        );
        assert!(stream.read(&source, &next).is_none());
    }
}
