//! One ephemeral, loopback-only URL per selected file. Tauri's custom URI scheme
//! buffers the entire response, which is unsuitable for unrestricted video GETs.
use futures_util::TryStreamExt;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Empty, StreamBody};
use http_range::ParseOptions;
use hyper::body::{Bytes, Frame, Incoming};
use hyper::{
    header, server::conn::http1, service::service_fn, Method, Request, Response, StatusCode,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::io::{self, SeekFrom};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::io::ReaderStream;

type Body = UnsyncBoxBody<Bytes, io::Error>;

pub struct VideoStream {
    pub url: String,
    media: Arc<Media>,
    task: Option<JoinHandle<()>>,
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        // Dropping the server's JoinSet also stops all in-flight reads and seeks.
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub(crate) struct Media {
    path: PathBuf,
    host: String,
    route: String,
    mime: &'static str,
}

fn video_type(extension: &str) -> &'static str {
    match extension {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "asf" => "video/x-ms-asf",
        "flv" => "video/x-flv",
        "f4v" => "video/mp4",
        "mpg" | "mpeg" | "m2v" | "vob" => "video/mpeg",
        "ts" | "mts" | "m2ts" => "video/mp2t",
        "3gp" => "video/3gpp",
        "3g2" => "video/3gpp2",
        "ogv" => "video/ogg",
        _ => "application/octet-stream",
    }
}

impl VideoStream {
    pub(crate) fn resolve(&self, route: &str) -> Option<Arc<Media>> {
        (self.media.route == route).then(|| self.media.clone())
    }

    pub async fn open(path: PathBuf) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.ok();
        let address = listener.as_ref().and_then(|tcp| tcp.local_addr().ok());
        let host = address.map_or_else(|| "localhost".into(), |addr| addr.to_string());
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let route = format!("/{}.{}", uuid::Uuid::new_v4(), extension);
        let scheme = if address.is_some() { "http" } else { "preview" };
        let url = format!("{scheme}://{host}{route}");
        let media = Arc::new(Media {
            path,
            host,
            route,
            mime: video_type(&extension),
        });
        let task = listener.map(|listener| Self::serve(listener, media.clone()));
        Self { url, media, task }
    }

    fn serve(listener: TcpListener, media: Arc<Media>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = connections.join_next(), if !connections.is_empty() => {}
                    accepted = listener.accept(), if connections.len() < 16 => {
                        let Ok((socket, _)) = accepted else { break };
                        let media = media.clone();
                        connections.spawn(async move {
                            let service = service_fn(move |request: Request<Incoming>| {
                                let media = media.clone();
                                async move { Ok::<_, Infallible>(media.respond(request).await) }
                            });
                            // A cancelled media request (seek, stop) normally closes the connection.
                            let _ = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .header_read_timeout(Duration::from_secs(10))
                                .serve_connection(TokioIo::new(socket), service).await;
                        });
                    }
                }
            }
        })
    }
}

fn empty() -> Body {
    Empty::new().map_err(|never| match never {}).boxed_unsync()
}

fn status(code: StatusCode) -> Response<Body> {
    Response::builder().status(code).body(empty()).unwrap()
}

impl Media {
    async fn respond<B>(&self, request: Request<B>) -> Response<Body> {
        // Only this exact capability URL is valid. Never derive a filesystem path from a request.
        if request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            != Some(&self.host)
        {
            return status(StatusCode::NOT_FOUND);
        }
        self.read(request, false).await
    }

    // Some WebViews disallow loopback media from a custom app origin. The
    // Tauri fallback must buffer its body, so only buffer bounded chunks.
    pub async fn native_response<B>(&self, request: Request<B>) -> Response<Vec<u8>> {
        let (parts, mut body) = self.read(request, true).await.into_parts();
        let mut bytes = Vec::new();
        while let Some(frame) = body.frame().await {
            let Some(data) = frame.ok().and_then(|f| f.into_data().ok()) else {
                return status(StatusCode::INTERNAL_SERVER_ERROR).map(|_| vec![]);
            };
            bytes.extend_from_slice(&data);
        }
        Response::from_parts(parts, bytes)
    }

    async fn read<B>(&self, request: Request<B>, buffered: bool) -> Response<Body> {
        if request.uri().path() != self.route || request.uri().query().is_some() {
            return status(StatusCode::NOT_FOUND);
        }
        let head = request.method() == Method::HEAD;
        if !head && request.method() != Method::GET {
            return Response::builder()
                .status(StatusCode::METHOD_NOT_ALLOWED)
                .header(header::ALLOW, "GET, HEAD")
                .body(empty())
                .unwrap();
        }
        let Ok(mut file) = tokio::fs::File::open(&self.path).await else {
            return status(StatusCode::NOT_FOUND);
        };
        let Ok(meta) = file.metadata().await else {
            return status(StatusCode::INTERNAL_SERVER_ERROR);
        };
        let len = meta.len();
        let mut response = Response::builder()
            .header(header::CONTENT_TYPE, self.mime)
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::ACCEPT_RANGES, "bytes");
        if head {
            return response
                .header(header::CONTENT_LENGTH, len)
                .body(empty())
                .unwrap();
        }

        const MAX_BUFFER: u64 = 64 * 1024 * 1024;
        let mut count = len;
        if let Some(value) = request.headers().get(header::RANGE) {
            let ranges = ParseOptions::strict().parse_bytes(value.as_bytes(), len);
            let range = match ranges.as_deref() {
                Ok([range]) if range.length > 0 && range.start < len => Some(range),
                _ => None,
            };
            let Some(range) = range else {
                return response
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                    .body(empty())
                    .unwrap();
            };
            count = range.length;
            let mut start = range.start;
            if buffered {
                let spec = value.to_str().unwrap_or_default().trim();
                let limit = if spec.ends_with('-') {
                    8 * 1024 * 1024
                } else {
                    MAX_BUFFER
                };
                count = count.min(limit);
                if spec.starts_with("bytes=-") {
                    start = len - count;
                }
            }
            if file.seek(SeekFrom::Start(start)).await.is_err() {
                return status(StatusCode::INTERNAL_SERVER_ERROR);
            }
            response = response.status(StatusCode::PARTIAL_CONTENT).header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{}/{len}", start + count - 1),
            );
        } else if buffered && len > MAX_BUFFER {
            // Never report a partial body as a successful full GET.
            return status(StatusCode::PAYLOAD_TOO_LARGE);
        }
        // The HTTP server streams the entire requested span, including suffixes and plain GET.
        let chunks = ReaderStream::with_capacity(file.take(count), 128 * 1024).map_ok(Frame::data);
        response
            .header(header::CONTENT_LENGTH, count)
            .body(StreamBody::new(chunks).boxed_unsync())
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    fn sample(path: PathBuf) -> Media {
        Media {
            path,
            host: "127.0.0.1:3000".into(),
            route: "/current.mp4".into(),
            mime: "video/mp4",
        }
    }

    fn get(range: Option<&str>) -> Request<()> {
        let mut req = Request::get("/current.mp4").header(header::HOST, "127.0.0.1:3000");
        if let Some(value) = range {
            req = req.header(header::RANGE, value);
        }
        req.body(()).unwrap()
    }

    #[tokio::test]
    async fn large_get_and_suffix_ranges_stream_to_the_real_end() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let len = 100 * 1024 * 1024;
        file.as_file().set_len(len).unwrap();
        let media = sample(file.path().to_owned());
        for (range, first, last) in [
            (None, 0, len - 1),
            (Some("bytes=0-1"), 0, 1),
            (Some("bytes=1741673-3187884"), 1_741_673, 3_187_884),
            (Some("bytes=100-"), 100, len - 1),
            (Some("bytes=100-9999999999"), 100, len - 1),
            (Some("bytes=-73400320"), len - 73_400_320, len - 1),
            (Some("bytes=-9999999999"), 0, len - 1),
        ] {
            let response = media.respond(get(range)).await;
            assert_eq!(
                response.headers()[header::CONTENT_LENGTH],
                (last - first + 1).to_string()
            );
            if range.is_some() {
                assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
                assert_eq!(
                    response.headers()[header::CONTENT_RANGE],
                    format!("bytes {first}-{last}/{len}")
                );
            } else {
                assert_eq!(response.status(), StatusCode::OK);
                assert!(!response.headers().contains_key(header::CONTENT_RANGE));
            }
            let chunk = response
                .into_body()
                .frame()
                .await
                .unwrap()
                .unwrap()
                .into_data()
                .unwrap();
            assert!(!chunk.is_empty() && chunk.len() <= 128 * 1024);
        }
    }

    #[tokio::test]
    async fn native_fallback_handles_head_plain_get_and_large_suffixes() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"example").unwrap();
        let media = sample(file.path().to_owned());
        let response = media.native_response(get(None)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.body(), b"example");
        let response = media.native_response(get(Some("bytes=-3"))).await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body(), b"ple");
        let len = 100 * 1024 * 1024;
        file.as_file().set_len(len).unwrap();
        let request = Request::head("/current.mp4").body(()).unwrap();
        let response = media.native_response(request).await;
        assert_eq!(response.headers()[header::CONTENT_LENGTH], len.to_string());
        assert!(response.body().is_empty());
        assert_eq!(
            media.native_response(get(None)).await.status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        let response = media.read(get(Some("bytes=-73400320")), true).await;
        assert_eq!(
            response.headers()[header::CONTENT_RANGE],
            "bytes 37748736-104857599/104857600"
        );
        let response = media.read(get(Some("bytes=100-")), true).await;
        assert_eq!(
            response.headers()[header::CONTENT_LENGTH],
            (8 * 1024 * 1024).to_string()
        );
    }

    #[tokio::test]
    async fn invalid_ranges_and_requests_for_other_files_are_rejected() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(5000).unwrap();
        let media = sample(file.path().to_owned());
        for header in [
            "bytes=5000-",
            "bytes=9-3",
            "bytes=-0",
            "bytes=0-1,5-9",
            "lines=0-1",
            "bytes=a-b",
            "bytes=",
        ] {
            let response = media.respond(get(Some(header))).await;
            assert_eq!(
                response.status(),
                StatusCode::RANGE_NOT_SATISFIABLE,
                "{header}"
            );
            assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes */5000");
        }
        let mut wrong_url = get(None);
        *wrong_url.uri_mut() = "/old.mp4".parse().unwrap();
        assert_eq!(
            media.respond(wrong_url).await.status(),
            StatusCode::NOT_FOUND
        );
        let mut wrong_host = get(None);
        wrong_host.headers_mut().remove(header::HOST);
        assert_eq!(
            media.respond(wrong_host).await.status(),
            StatusCode::NOT_FOUND
        );
        let mut post = get(None);
        *post.method_mut() = Method::POST;
        assert_eq!(
            media.respond(post).await.status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
        drop(file);
        assert_eq!(
            media.respond(get(None)).await.status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn loopback_serves_only_the_selected_file_with_get_head_and_seeks() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("原片 #100%.MOV");
        let data: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        std::fs::write(&path, &data).unwrap();
        let stream = VideoStream::open(path).await;
        let url: hyper::Uri = stream.url.parse().unwrap();
        let addr = url.authority().unwrap().as_str();
        assert!(addr.starts_with("127.0.0.1:"));
        assert!(!url.path().contains('%'));
        for (method, extra, expected_status, expected_data) in [
            ("GET", "", "200", &data[..]),
            ("HEAD", "Range: bytes=0-1\r\n", "200", &data[..0]),
            ("GET", "Range: bytes=250-259\r\n", "206", &data[250..260]),
            ("GET", "Range: bytes=-3\r\n", "206", &data[4997..]),
        ] {
            let mut socket = tokio::net::TcpStream::connect(addr).await.unwrap();
            let request = format!(
                "{method} {} HTTP/1.1\r\nHost: {addr}\r\n{extra}Connection: close\r\n\r\n",
                url.path()
            );
            socket.write_all(request.as_bytes()).await.unwrap();
            let mut response = vec![];
            socket.read_to_end(&mut response).await.unwrap();
            let end = response
                .windows(4)
                .position(|part| part == b"\r\n\r\n")
                .unwrap();
            let headers = String::from_utf8_lossy(&response[..end]).to_lowercase();
            assert!(headers.starts_with(&format!("http/1.1 {expected_status} ")));
            assert!(headers.contains("content-type: video/quicktime"));
            assert!(headers.contains("accept-ranges: bytes"));
            if method == "HEAD" {
                assert!(headers.contains("content-length: 5000"));
            }
            assert_eq!(&response[end + 4..], expected_data);
        }
        drop(stream);
        tokio::task::yield_now().await;
        assert!(tokio::net::TcpStream::connect(addr).await.is_err());
    }
}
