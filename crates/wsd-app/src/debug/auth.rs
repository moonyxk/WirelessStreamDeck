//! Admin login for the debug mode: the browser signs in on the website, which
//! redirects to a one-shot loopback listener with an Ed25519-signed token.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use time::OffsetDateTime;

/// The website's login page; `WSD_AUTH_URL` overrides it at build time.
pub const AUTH_URL: &str = match option_env!("WSD_AUTH_URL") {
    Some(url) if !url.is_empty() => url,
    _ => "https://wsd.service-runner.org/auth",
};
/// Prefix the website signs in front of every token payload.
const TOKEN_CONTEXT: &str = "wsd-debug-v1.";
const TOKEN_SCOPE: &str = "wsd-debug";
const MAX_TOKEN_LIFETIME: i64 = 600;
const CLOCK_SKEW: i64 = 120;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const REQUEST_LIMIT: u64 = 16 * 1024;

/// The admin public key embedded at build time as `WSD_ADMIN_PUBKEY`.
#[must_use]
pub fn admin_public_key() -> Option<VerifyingKey> {
    parse_public_key(option_env!("WSD_ADMIN_PUBKEY")?)
}

#[must_use]
pub fn parse_public_key(value: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = STANDARD.decode(value.trim()).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminClaims {
    pub sub: String,
    pub exp: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginError {
    TimedOut,
    Cancelled,
    Rejected(String),
    Io(String),
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimedOut => formatter.write_str("login timed out"),
            Self::Cancelled => formatter.write_str("login cancelled"),
            Self::Rejected(reason) => write!(formatter, "login rejected: {reason}"),
            Self::Io(error) => write!(formatter, "login failed: {error}"),
        }
    }
}

#[derive(Deserialize)]
struct TokenClaims {
    v: u8,
    scope: String,
    sub: String,
    state: String,
    iat: i64,
    exp: i64,
}

/// Checks a token from the website against the embedded key, the expected
/// `state` and the clock (`now` in Unix seconds).
pub fn verify_token(
    key: &VerifyingKey,
    token: &str,
    state: &str,
    now: i64,
) -> Result<AdminClaims, String> {
    let (payload, signature) = token
        .split_once('.')
        .filter(|(_, signature)| !signature.contains('.'))
        .ok_or("malformed token")?;
    let signature: [u8; 64] = URL_SAFE_NO_PAD
        .decode(signature)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("malformed signature")?;
    let message = format!("{TOKEN_CONTEXT}{payload}");
    key.verify_strict(message.as_bytes(), &Signature::from_bytes(&signature))
        .map_err(|_| "invalid signature")?;
    let claims: TokenClaims = URL_SAFE_NO_PAD
        .decode(payload)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or("malformed claims")?;
    if claims.v != 1 || claims.scope != TOKEN_SCOPE {
        return Err("wrong token type".into());
    }
    if claims.state != state {
        return Err("state mismatch".into());
    }
    if claims.exp <= now
        || claims.iat > now + CLOCK_SKEW
        || claims.exp <= claims.iat
        || claims.exp - claims.iat > MAX_TOKEN_LIFETIME
    {
        return Err("token expired".into());
    }
    Ok(AdminClaims {
        sub: claims.sub,
        exp: claims.exp,
    })
}

/// A running login: a loopback listener waiting for the website's redirect.
/// Dropping it stops the listener.
pub struct Login {
    pub url: String,
    results: Receiver<Result<AdminClaims, LoginError>>,
    cancel: Arc<AtomicBool>,
}

impl Login {
    /// Binds the listener and returns the page to open in the browser.
    pub fn start(key: VerifyingKey, auth_url: &str) -> Result<Self, LoginError> {
        let io = |error: &dyn std::fmt::Display| LoginError::Io(error.to_string());
        let mut random = [0_u8; 32];
        getrandom::fill(&mut random).map_err(|error| io(&error))?;
        let state = URL_SAFE_NO_PAD.encode(random);
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| io(&error))?;
        listener.set_nonblocking(true).map_err(|error| io(&error))?;
        let port = listener.local_addr().map_err(|error| io(&error))?.port();
        let callback = format!("http://127.0.0.1:{port}/callback");
        let url = url::Url::parse_with_params(
            auth_url,
            [("callback", callback.as_str()), ("state", state.as_str())],
        )
        .map_err(|error| io(&error))?
        .to_string();
        let (sender, results) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("wsd-debug-login".into())
            .spawn(move || {
                let result = listen(&listener, &key, &state, &stop);
                let _ = sender.send(result);
            })
            .map_err(|error| io(&error))?;
        Ok(Self {
            url,
            results,
            cancel,
        })
    }

    /// The outcome once the browser came back, the login timed out or failed.
    pub fn poll(&self) -> Option<Result<AdminClaims, LoginError>> {
        match self.results.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(LoginError::Cancelled)),
        }
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn listen(
    listener: &TcpListener,
    key: &VerifyingKey,
    state: &str,
    cancel: &AtomicBool,
) -> Result<AdminClaims, LoginError> {
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(LoginError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(LoginError::TimedOut);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(result) = handle(stream, key, state) {
                    return result;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(LoginError::Io(error.to_string())),
        }
    }
}

/// Answers one request; `None` keeps waiting (an unrelated request or a stale tab).
fn handle(
    mut stream: TcpStream,
    key: &VerifyingKey,
    state: &str,
) -> Option<Result<AdminClaims, LoginError>> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    if BufReader::new((&stream).take(REQUEST_LIMIT))
        .read_line(&mut line)
        .is_err()
    {
        return None;
    }
    let Some(query) = callback_query(&line) else {
        respond(&mut stream, "404 Not Found", "Not found.");
        return None;
    };
    let mut token = None;
    let mut returned_state = None;
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match name.as_ref() {
            "token" => token = Some(value.into_owned()),
            "state" => returned_state = Some(value.into_owned()),
            _ => {}
        }
    }
    if returned_state.as_deref() != Some(state) {
        respond(
            &mut stream,
            "400 Bad Request",
            "This login link is outdated. Start the login again with F8.",
        );
        return None;
    }
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let result = token
        .ok_or_else(|| "missing token".to_owned())
        .and_then(|token| verify_token(key, &token, state, now));
    match result {
        Ok(claims) => {
            respond(
                &mut stream,
                "200 OK",
                "Debug mode unlocked. You can close this tab and return to Wireless Stream Deck.",
            );
            Some(Ok(claims))
        }
        Err(reason) => {
            respond(
                &mut stream,
                "403 Forbidden",
                "The login could not be verified. Start it again with F8.",
            );
            Some(Err(LoginError::Rejected(reason)))
        }
    }
}

/// The query of `GET /callback?… HTTP/1.1`, or `None` for anything else.
fn callback_query(request_line: &str) -> Option<&str> {
    let mut parts = request_line.split_whitespace();
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    (path == "/callback").then_some(query)
}

fn respond(stream: &mut TcpStream, status: &str, message: &str) {
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>Wireless Stream Deck</title></head>\
         <body style=\"font-family:system-ui,sans-serif;background:#090e15;color:#f2f6fb;\
         display:grid;place-items:center;height:100vh;margin:0\"><p>{message}</p></body></html>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer as _, SigningKey};

    use super::*;

    const STATE: &str = "abcdefghijklmnopqrstuvwxyz012345";

    fn token(signing: &SigningKey, claims: &serde_json::Value) -> String {
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signature = signing.sign(format!("{TOKEN_CONTEXT}{payload}").as_bytes());
        format!("{payload}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    fn claims(state: &str, iat: i64, exp: i64) -> serde_json::Value {
        serde_json::json!({
            "v": 1, "scope": "wsd-debug", "sub": "root", "state": state, "iat": iat, "exp": exp
        })
    }

    #[test]
    fn accepts_only_fresh_tokens_for_this_login() {
        let signing = SigningKey::from_bytes(&[7; 32]);
        let key = signing.verifying_key();
        let now = 1_800_000_000;
        let valid = token(&signing, &claims(STATE, now, now + 300));
        assert_eq!(
            verify_token(&key, &valid, STATE, now + 10),
            Ok(AdminClaims {
                sub: "root".into(),
                exp: now + 300
            })
        );
        assert_eq!(
            verify_token(&key, &valid, STATE, now + 300).unwrap_err(),
            "token expired"
        );
        assert_eq!(
            verify_token(&key, &valid, "another-state-another-state", now).unwrap_err(),
            "state mismatch"
        );
        let long = token(&signing, &claims(STATE, now, now + 3_600));
        assert!(verify_token(&key, &long, STATE, now).is_err());

        let mut wrong_scope = claims(STATE, now, now + 300);
        wrong_scope["scope"] = "wsd-plugins".into();
        assert_eq!(
            verify_token(&key, &token(&signing, &wrong_scope), STATE, now).unwrap_err(),
            "wrong token type"
        );

        let other = SigningKey::from_bytes(&[8; 32]);
        let forged = token(&other, &claims(STATE, now, now + 300));
        assert_eq!(
            verify_token(&key, &forged, STATE, now).unwrap_err(),
            "invalid signature"
        );
        let (_, signature) = valid.split_once('.').unwrap();
        let swapped = format!(
            "{}.{signature}",
            URL_SAFE_NO_PAD.encode(claims(STATE, now, now + 600).to_string())
        );
        assert!(verify_token(&key, &swapped, STATE, now).is_err());
        assert!(verify_token(&key, "garbage", STATE, now).is_err());
    }

    /// Produced by `signDebugToken` in `web/lib/auth.ts` with the seed `[7; 32]`.
    #[test]
    fn verifies_a_token_signed_by_the_website() {
        let key = parse_public_key("6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=").unwrap();
        assert_eq!(key, SigningKey::from_bytes(&[7; 32]).verifying_key());
        let token = "eyJ2IjoxLCJzY29wZSI6IndzZC1kZWJ1ZyIsInN1YiI6InJvb3QiLCJzdGF0ZSI6ImFiY2RlZmdoaWprbG1ub3BxcnN0dXZ3eHl6MDEyMzQ1IiwiaWF0IjoxODAwMDAwMDAwLCJleHAiOjE4MDAwMDAzMDB9.BTlJwDO9kHeRvbjehMK3XMDUVl2Yw6G7F7YojZwSRBbJQ-_Btz2b-2_tZTI4WSTedB97Vt9pkbIBXYDuYCFIBQ";
        assert_eq!(
            verify_token(&key, token, STATE, 1_800_000_010).map(|claims| claims.sub),
            Ok("root".to_owned())
        );
    }

    #[test]
    fn parses_the_embedded_key_format() {
        let key = SigningKey::from_bytes(&[7; 32]).verifying_key();
        assert_eq!(
            parse_public_key(&STANDARD.encode(key.to_bytes())),
            Some(key)
        );
        assert_eq!(parse_public_key("not base64"), None);
        assert_eq!(parse_public_key(&STANDARD.encode([1_u8; 16])), None);
    }

    #[test]
    fn accepts_only_the_callback_path() {
        assert_eq!(
            callback_query("GET /callback?state=a&token=b HTTP/1.1\r\n"),
            Some("state=a&token=b")
        );
        assert_eq!(callback_query("GET /favicon.ico HTTP/1.1\r\n"), None);
        assert_eq!(callback_query("POST /callback?x HTTP/1.1\r\n"), None);
    }

    #[test]
    fn loopback_login_returns_the_verified_admin() {
        let signing = SigningKey::from_bytes(&[9; 32]);
        let login = Login::start(signing.verifying_key(), "https://wsd.example/auth").unwrap();
        let url = url::Url::parse(&login.url).unwrap();
        assert_eq!(url.path(), "/auth");
        let query = url
            .query_pairs()
            .collect::<std::collections::BTreeMap<_, _>>();
        let callback = url::Url::parse(&query["callback"]).unwrap();
        assert_eq!(callback.host_str(), Some("127.0.0.1"));
        assert_eq!(callback.path(), "/callback");
        let state = query["state"].to_string();
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let token = token(&signing, &claims(&state, now, now + 300));

        let get = |target: String| {
            let mut stream = TcpStream::connect(("127.0.0.1", callback.port().unwrap())).unwrap();
            write!(stream, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        assert!(get("/favicon.ico".into()).starts_with("HTTP/1.1 404"));
        assert!(get("/callback?state=stale&token=x".into()).starts_with("HTTP/1.1 400"));
        assert!(get(format!("/callback?state={state}&token={token}")).starts_with("HTTP/1.1 200"));

        let deadline = Instant::now() + Duration::from_secs(5);
        let result = loop {
            if let Some(result) = login.poll() {
                break result;
            }
            assert!(Instant::now() < deadline, "login did not finish");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(result.unwrap().sub, "root");
    }
}
