use std::time::{Duration, Instant};

use http::header::{
    AUTHORIZATION, CONTENT_LENGTH, COOKIE, HOST, PROXY_AUTHORIZATION, TRANSFER_ENCODING,
};
use http::{HeaderMap, Method};
use url::Url;

use crate::{with_headers, HttpRequest, HttpResponse, TransportError};

pub fn call(request: HttpRequest, timeout: Duration) -> Result<HttpResponse, TransportError> {
    call_with_redirects(request, timeout, 0)
}

pub fn call_with_redirects(
    request: HttpRequest,
    timeout: Duration,
    max_redirects: usize,
) -> Result<HttpResponse, TransportError> {
    // Check each destination before ureq can send a request to it.
    let agent: ureq::Agent = ureq::AgentBuilder::new().redirects(0).build();
    let mut url: Url = request.url().unwrap();
    let mut method: Method = request.method;
    let mut headers: HeaderMap = request.headers;
    let start: Instant = Instant::now();
    let initial: ureq::Request = with_headers(agent.request_url(method.as_str(), &url), &headers);
    let mut response: ureq::Response = send(initial, request.body.as_deref(), &url, timeout)?;

    for _ in 0..max_redirects {
        let (Some(next_method), Some(location)) =
            (redirect_method(response.status(), &method), response.header("location"))
        else {
            break;
        };
        let next_url: Url = redirect_url(&url, location)?;
        if url.origin() != next_url.origin() {
            // Let ureq set Host for the new origin.
            headers.remove(HOST);
        }
        url = next_url;
        method = next_method;

        // Do not forward credentials or send the body again.
        for name in [
            AUTHORIZATION,
            PROXY_AUTHORIZATION,
            COOKIE,
            CONTENT_LENGTH,
            TRANSFER_ENCODING,
        ] {
            headers.remove(name);
        }

        let remaining: Duration = timeout
            .checked_sub(start.elapsed())
            .ok_or_else(|| TransportError::Timeout(url.clone(), timeout))?;
        let next: ureq::Request = with_headers(agent.request_url(method.as_str(), &url), &headers);
        response = send(next, None, &url, remaining)?;
    }

    Ok(response.into())
}

fn redirect_method(status: u16, method: &Method) -> Option<Method> {
    // Match ureq's redirect behavior. For 307 and 308, do not replay requests that can
    // have a body.
    match (status, method) {
        (301..=303, &Method::GET | &Method::HEAD) => Some(method.clone()),
        (301..=303, _) => Some(Method::GET),
        (307 | 308, &Method::GET | &Method::HEAD | &Method::OPTIONS | &Method::TRACE) => {
            Some(method.clone())
        }
        _ => None,
    }
}

fn redirect_url(from: &Url, location: &str) -> Result<Url, TransportError> {
    let to: Url = from
        .join(location)
        .map_err(|_| TransportError::Other("Redirect has an invalid destination URL".into()))?;
    match (from.scheme(), to.scheme()) {
        ("https", "http") => {
            Err(TransportError::Other("Fire refused a redirect from HTTPS to HTTP".into()))
        }
        (_, "http" | "https") => Ok(to),
        _ => Err(TransportError::Other("Redirect destination must use HTTP or HTTPS".into())),
    }
}

fn send(
    request: ureq::Request,
    body: Option<&str>,
    url: &Url,
    timeout: Duration,
) -> Result<ureq::Response, TransportError> {
    let request: ureq::Request = request.timeout(timeout);
    let result: Result<ureq::Response, ureq::Error> = match body {
        Some(body) => request.send_string(body),
        None => request.call(),
    };

    match result {
        Ok(response) | Err(ureq::Error::Status(_, response)) => Ok(response),
        Err(ureq::Error::Transport(trans)) => match trans.kind() {
            ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed | ureq::ErrorKind::Io => {
                Err(TransportError::Connection(url.clone()))
            }
            _ => Err(TransportError::Other(
                trans.message().unwrap_or("Unknown transport error").to_string(),
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{redirect_method, redirect_url, Method, TransportError, Url};

    #[test]
    fn changes_post_to_get_for_303_but_does_not_replay_post_for_307() {
        assert_eq!(redirect_method(303, &Method::POST), Some(Method::GET));
        assert_eq!(redirect_method(307, &Method::POST), None);
    }

    #[test]
    fn rejects_a_redirect_from_https_to_http() {
        let url: Url = Url::parse("https://example.test/secure").unwrap();
        assert!(matches!(
            redirect_url(&url, "HtTp://example.test/insecure"),
            Err(TransportError::Other(message)) if message.contains("HTTPS to HTTP")
        ));
    }

    #[test]
    fn allows_a_redirect_from_http_to_https() {
        let url: Url = Url::parse("http://example.test/start").unwrap();
        let next: Url = redirect_url(&url, "https://example.test/secure").unwrap();
        assert_eq!(next.as_str(), "https://example.test/secure");
    }

    #[test]
    fn resolves_a_relative_location_against_the_current_url() {
        let url: Url = Url::parse("https://example.test/path/start").unwrap();
        let next: Url = redirect_url(&url, "next").unwrap();
        assert_eq!(next.as_str(), "https://example.test/path/next");
    }

    #[test]
    fn rejects_non_http_destinations() {
        let url: Url = Url::parse("http://example.test/start").unwrap();
        assert!(redirect_url(&url, "file:///example").is_err());
    }

    #[test]
    fn rejects_a_malformed_location() {
        let url: Url = Url::parse("http://example.test/start").unwrap();
        assert!(redirect_url(&url, "http://[").is_err());
    }
}
