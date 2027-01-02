//! One request over HTTP, for the few things that are no session: signing in
//! and out, and what the app looks up. Redirects are not followed.
use crate::service::{reach, tls, Failure};
use crate::worker;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::{header, Request, Uri};
use hyper_util::rt::TokioIo;
use std::future::Future;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;

const LASTS: Duration = Duration::from_secs(20);
const MAX_BODY: usize = 256 * 1024;

/// `value` as a part of an address or a form.
pub(crate) fn encoded(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                text.push(byte.into());
            }
            _ => text += &format!("%{byte:02X}"),
        }
    }
    text
}

pub(crate) fn form(fields: &[(&str, &str)]) -> String {
    let fields = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", encoded(value)));
    fields.collect::<Vec<_>>().join("&")
}

/// What is at this address, if it answers with a success. It runs beside the
/// application, and ends when nobody waits for the answer any more.
pub fn get(address: &str) -> impl Future<Output = Option<Vec<u8>>> {
    let address = address.to_owned();
    let (mut done, answer) = tokio::sync::oneshot::channel();
    worker::spawn(async move {
        let answer = tokio::select! {
            answer = request(&address, None) => answer,
            () = done.closed() => return,
        };
        let _ = done.send(answer.ok().filter(|(status, _)| *status == 200));
    });
    async move { answer.await.ok().flatten().map(|(_, body)| body) }
}

/// The status and the body of the answer. With a form it is a POST.
pub(crate) async fn request(
    address: &str,
    form: Option<String>,
) -> Result<(u16, Vec<u8>), Failure> {
    let uri: Uri = address.parse().map_err(|_| Failure::Unreachable)?;
    let host = uri.host().ok_or(Failure::Unreachable)?.to_owned();
    let answer = async {
        if uri.scheme_str() == Some("https") {
            let stream = reach(&host, uri.port_u16().unwrap_or(443)).await?;
            let name = ServerName::try_from(host.clone()).map_err(|_| Failure::Unreachable)?;
            let stream = TlsConnector::from(tls()?).connect(name, stream).await;
            let stream = stream.map_err(|_| Failure::Unreachable)?;
            return exchange(stream, &uri, form).await;
        }
        // Only a test speaks to this computer, and nothing else goes unencrypted.
        if host != "127.0.0.1" {
            return Err(Failure::Unreachable);
        }
        let stream = reach(&host, uri.port_u16().unwrap_or(80)).await?;
        exchange(stream, &uri, form).await
    };
    let answer = tokio::time::timeout(LASTS, answer).await;
    answer.unwrap_or(Err(Failure::Silent))
}

async fn exchange(
    stream: impl AsyncRead + AsyncWrite + Send + Unpin + 'static,
    uri: &Uri,
    form: Option<String>,
) -> Result<(u16, Vec<u8>), Failure> {
    let unreachable = |_| Failure::Unreachable;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(unreachable)?;
    let connection = tokio::spawn(async move {
        let _ = connection.await;
    });
    let authority = uri.authority().map_or("", |it| it.as_str());
    let path = uri.path_and_query().map_or("/", |it| it.as_str());
    let request = Request::builder()
        .uri(path)
        .method(if form.is_some() { "POST" } else { "GET" })
        .header(header::HOST, authority)
        .header(header::ACCEPT, "application/json")
        .header(header::USER_AGENT, "Splitty");
    let request = match form {
        Some(_) => request.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded"),
        None => request,
    };
    let body = Full::new(Bytes::from(form.unwrap_or_default()));
    let request = request.body(body).map_err(|_| Failure::Unreachable)?;
    let answer = sender.send_request(request).await.map_err(unreachable)?;
    let status = answer.status().as_u16();
    let body = Limited::new(answer.into_body(), MAX_BODY).collect().await;
    connection.abort();
    let body = body.map_err(|_| Failure::Unreachable)?.to_bytes().to_vec();
    Ok((status, body))
}

#[cfg(test)]
mod tests {
    use super::get;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn only_a_success_has_a_body_and_the_request_says_no_more_than_the_app() {
        for (status, expected) in [
            ("200 OK", Some(b"{}".to_vec())),
            ("301 Moved Permanently", None),
            ("403 Forbidden", None),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}/latest", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut asked = Vec::new();
                while !asked.ends_with(b"\r\n\r\n") {
                    asked.push(stream.read_u8().await.unwrap());
                }
                let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 2\r\n\r\n{{}}");
                stream.write_all(answer.as_bytes()).await.unwrap();
                String::from_utf8(asked).unwrap().to_lowercase()
            });
            assert_eq!(get(&address).await, expected, "{status}");
            let asked = server.await.unwrap();
            assert!(asked.starts_with("get /latest http/1.1\r\n"), "{asked}");
            let mut names: Vec<_> = asked
                .lines()
                .skip(1)
                .filter_map(|line| line.split_once(':'))
                .map(|(name, _)| name)
                .collect();
            names.sort_unstable();
            assert_eq!(names, ["accept", "host", "user-agent"]);
            assert!(asked.contains("user-agent: splitty\r\n"), "{asked}");
        }
        assert_eq!(get("http://192.0.2.1/").await, None, "not encrypted");
    }

    #[tokio::test]
    async fn a_request_ends_when_nobody_waits_for_it() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let waiting = get(&format!("http://{}/", listener.local_addr().unwrap()));
        let (mut stream, _) = listener.accept().await.unwrap();
        drop(waiting);
        let mut asked = Vec::new();
        let end = stream.read_to_end(&mut asked);
        let end = tokio::time::timeout(std::time::Duration::from_secs(5), end).await;
        assert!(end.is_ok(), "the connection is still open");
    }
}
