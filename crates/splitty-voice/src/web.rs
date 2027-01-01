//! One request over HTTP, for the few things that are no session: signing in
//! and out. Redirects are not followed.
use crate::service::{reach, tls, Failure};
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::{header, Request, Uri};
use hyper_util::rt::TokioIo;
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
