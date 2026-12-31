use crate::mpv::audio::Audio;

pub fn check_bundled_audio() -> Result<(), String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let sample = temp.path().join("播放器 自检 #100%.wav");
    // One second of unsigned mono PCM. 48 kHz covers all ten EQ bands up to 16 kHz.
    const RATE: u32 = 48_000;
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + RATE).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(b"\x01\0\x08\0data");
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.resize(44 + RATE as usize, 128);
    std::fs::write(&sample, wav).map_err(|e| e.to_string())?;
    eprintln!("[libmpv] 检查 WAV 音轨解码");
    let a = Audio::open(&sample, true, "").map_err(|e| format!("WAV 解码失败，{}", e.message))?;
    if (a.duration() - 1.).abs() > 0.05 {
        return Err("WAV 解码时长异常".into());
    }
    eprintln!("[libmpv] 检查十段均衡器与增益");
    a.equalizer([1.; 10], 0.).map_err(|e| format!("均衡器自检失败，{}", e.message))?;
    a.equalizer([0.; 10], 0.).map_err(|e| format!("均衡器复位失败，{}", e.message))?;
    drop(a);
    eprintln!("[libmpv] 检查 MKV / H.264 解码与首帧渲染");
    let video = temp.path().join("video.mkv");
    let ffmpeg = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(crate::paths::exe("ffmpeg"));
    let result = std::process::Command::new(ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=160x90:d=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video)
        .status()
        .map_err(|e| e.to_string())?;
    if !result.success() {
        return Err("内置 FFmpeg 无法生成视频自检样片".into());
    }
    crate::mpv::check_renderer(&video).map_err(|e| format!("视频自检失败，{}", e.message))?;
    eprintln!("[libmpv] 音视频自检通过");
    Ok(())
}
