//! Never infer active hardware decoding from codec support, load or frame rate.
#[tauri::command]
pub async fn video_decoder(
    window: tauri::WebviewWindow,
    source: String,
    codec: String,
) -> Option<String> {
    if window.label() != "main" || source.is_empty() || source.len() > 16384 {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        // WKWebView does not publish the hardware flag of its VTDecompressionSession.
        #[link(name = "VideoToolbox", kind = "framework")]
        extern "C" {
            fn VTIsHardwareDecodeSupported(codec: u32) -> u8;
        }
        let code = match codec.as_str() {
            "h264" => b"avc1",
            "hevc" => b"hvc1",
            "vp9" => b"vp09",
            "av1" => b"av01",
            _ => return None,
        };
        let supported = unsafe { VTIsHardwareDecodeSupported(u32::from_be_bytes(*code)) };
        Some(
            if supported != 0 {
                "系统支持 · 启用状态未知"
            } else {
                "系统未报告支持"
            }
            .into(),
        )
    }
    #[cfg(windows)]
    {
        let _ = codec;
        windows_probe::read(window, source).await
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = codec;
        None
    }
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct PlayerInfo {
    matched: bool,
    decoder: Option<&'static str>,
}

#[cfg(any(windows, test))]
impl PlayerInfo {
    // Keep only a match bit and known decoder names. Other players may be previews.
    fn update(&mut self, data: &serde_json::Value, source: &str) {
        if let Some(events) = data["events"].as_array() {
            for event in events {
                let Some(value) = event["value"].as_str() else {
                    continue;
                };
                let Ok(row) = serde_json::from_str::<serde_json::Value>(value) else {
                    continue;
                };
                if row["event"] == "kLoad" {
                    self.matched = row["url"] == source;
                }
            }
        }
        if let Some(properties) = data["properties"].as_array() {
            for property in properties {
                if property["name"] != "kVideoDecoderName" {
                    continue;
                }
                self.decoder = match property["value"].as_str().unwrap_or("").trim_matches('"') {
                    "D3D11VideoDecoder" => Some("已启用 · D3D11"),
                    "D3D12VideoDecoder" => Some("已启用 · D3D12"),
                    "FFmpegVideoDecoder" | "Dav1dVideoDecoder" | "VpxVideoDecoder"
                    | "AomVideoDecoder" => Some("未启用 · 软件解码"),
                    _ => None,
                };
            }
        }
    }
}

#[cfg(windows)]
mod windows_probe {
    use super::PlayerInfo;
    use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};
    use webview2_com::{
        take_pwstr, CallDevToolsProtocolMethodCompletedHandler as Done,
        DevToolsProtocolEventReceivedEventHandler as Handler,
        Microsoft::Web::WebView2::Win32::ICoreWebView2DevToolsProtocolEventReceiver as Receiver,
    };
    use windows::core::{w, PWSTR};

    struct Listener(Receiver, i64);
    impl Drop for Listener {
        fn drop(&mut self) {
            unsafe {
                let _ = self.0.remove_DevToolsProtocolEventReceived(self.1);
            }
        }
    }

    // Take one snapshot on the WebView's UI thread. No debugging port or persistent listener.
    pub async fn read(window: tauri::WebviewWindow, source: String) -> Option<String> {
        static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = LOCK.try_lock().ok()?;
        let (send, receive) = tokio::sync::oneshot::channel();
        window
            .with_webview(move |view| unsafe {
                let Ok(web) = view.controller().CoreWebView2() else {
                    return;
                };
                let players = Rc::new(RefCell::new(HashMap::<String, PlayerInfo>::new()));
                let mut registrations = Vec::new();
                for event in [
                    w!("Media.playerPropertiesChanged"),
                    w!("Media.playerEventsAdded"),
                ] {
                    let Ok(receiver) = web.GetDevToolsProtocolEventReceiver(event) else {
                        return;
                    };
                    let state = players.clone();
                    let url = source.clone();
                    let handler = Handler::create(Box::new(move |_, event| {
                        let Some(event) = event else { return Ok(()) };
                        let mut json = PWSTR::null();
                        event.ParameterObjectAsJson(&mut json)?;
                        if let Ok(data) =
                            serde_json::from_str::<serde_json::Value>(&take_pwstr(json))
                        {
                            if let Some(id) = data["playerId"].as_str() {
                                state
                                    .borrow_mut()
                                    .entry(id.into())
                                    .or_default()
                                    .update(&data, &url);
                            }
                        }
                        Ok(())
                    }));
                    let mut token = 0;
                    if receiver
                        .add_DevToolsProtocolEventReceived(&handler, &mut token)
                        .is_err()
                    {
                        return;
                    }
                    registrations.push(Listener(receiver, token));
                }
                let core = web.clone();
                let done = Done::create(Box::new(move |status, _| {
                    status?;
                    let finish = Done::create(Box::new(move |_, _| {
                        drop(registrations);
                        let players = players.borrow();
                        let mut hits = players.values().filter(|p| p.matched);
                        let first = hits.next().and_then(|p| p.decoder);
                        if hits.all(|p| p.decoder == first) {
                            let _ = send.send(first.map(String::from));
                        }
                        Ok(())
                    }));
                    core.CallDevToolsProtocolMethod(w!("Media.disable"), w!("{}"), &finish)
                }));
                let _ = web.CallDevToolsProtocolMethod(w!("Media.enable"), w!("{}"), &done);
            })
            .ok()?;
        tokio::time::timeout(Duration::from_secs(2), receive)
            .await
            .ok()?
            .ok()?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn requires_exact_source_and_explicit_decoder() {
        let mut player = PlayerInfo::default();
        let load =
            json!({"events":[{"value":json!({"event":"kLoad","url":"preview://a"}).to_string()}]});
        player.update(&load, "preview://b");
        assert!(!player.matched);
        player.update(&load, "preview://a");
        assert!(player.matched);
        for (name, known) in [
            ("D3D11VideoDecoder", true),
            ("FFmpegVideoDecoder", true),
            ("MojoVideoDecoder", false),
        ] {
            player.update(
                &json!({"properties":[{"name":"kVideoDecoderName","value":name}]}),
                "preview://a",
            );
            assert_eq!(player.decoder.is_some(), known);
        }
    }
}
