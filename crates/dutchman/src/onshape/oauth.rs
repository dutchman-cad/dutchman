//! Desktop authorization. The relay alone holds the app secret.
//! State is the only CSRF guard: the current relay exchange contract carries code and redirect_uri, with no PKCE verifier.
use super::{Error, ErrorKind, Result};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const NOT_CONFIGURED: &str =
    "Sign-in with Onshape is coming soon. Use API keys for now: run `dutchman onshape login --api-keys`.";
pub const NOT_AVAILABLE: &str = "Onshape sign-in is not available yet. Use API keys instead: run `dutchman onshape login --api-keys`, or use the API-key fields in the app.";
pub const OOB: &str = "urn:ietf:wg:oauth:2.0:oob";
fn auth_error(message: &'static str) -> Error {
    Error::new(ErrorKind::Auth, message)
}

/// Check cancellation again before committing a completed token exchange.
pub fn check_canceled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(auth_error("Onshape sign-in canceled."))
    } else {
        Ok(())
    }
}

/// Whether browser sign-in has a registered client id, without starting authorization.
pub fn configured() -> bool {
    std::env::var("DUTCHMAN_ONSHAPE_CLIENT_ID")
        .ok()
        .or_else(|| option_env!("DUTCHMAN_ONSHAPE_CLIENT_ID").map(str::to_owned))
        .is_some_and(|id| !id.trim().is_empty())
}

pub struct Authorization {
    listener: Option<TcpListener>,
    state: String,
    pub redirect_uri: String,
    pub url: String,
}
impl Authorization {
    pub fn start() -> Result<Self> {
        let client = std::env::var("DUTCHMAN_ONSHAPE_CLIENT_ID")
            .ok()
            .or_else(|| option_env!("DUTCHMAN_ONSHAPE_CLIENT_ID").map(str::to_owned));
        Self::with_client(client.as_deref(), 53682..=53685)
    }
    /// Injectable ports and client id; callers open `url` using their own browser seam.
    pub fn with_client(client: Option<&str>, ports: impl IntoIterator<Item = u16>) -> Result<Self> {
        let client = client
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| auth_error(NOT_CONFIGURED))?;
        let listener = ports
            .into_iter()
            .find_map(|port| TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).ok());
        let redirect_uri = match &listener {
            Some(listener) => {
                listener.set_nonblocking(true).map_err(|_| {
                    auth_error("Could not start Onshape sign-in; use API keys instead.")
                })?;
                let port = listener
                    .local_addr()
                    .map_err(|_| auth_error("Could not start Onshape sign-in; retry."))?
                    .port();
                format!("http://localhost:{port}/callback")
            }
            None => OOB.to_owned(),
        };
        let mut random = [0u8; 32];
        getrandom::fill(&mut random)
            .map_err(|_| auth_error("Could not generate sign-in state; retry."))?;
        let state: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let mut url = url::Url::parse("https://oauth.onshape.com/oauth/authorize")
            .map_err(|_| auth_error(NOT_CONFIGURED))?;
        url.query_pairs_mut().extend_pairs([
            ("client_id", client),
            ("redirect_uri", &redirect_uri),
            ("response_type", "code"),
            ("state", &state),
            ("scope", "OAuth2Read"),
        ]);
        Ok(Self {
            listener,
            state,
            redirect_uri,
            url: url.into(),
        })
    }
    pub fn is_oob(&self) -> bool {
        self.listener.is_none()
    }
    pub fn pasted_code(&self, code: &str) -> Result<String> {
        if !self.is_oob() {
            return Err(auth_error("Finish signing in in your browser."));
        }
        checked_code(code)
    }
    pub fn wait(&self, cancel: &AtomicBool, timeout: Duration) -> Result<String> {
        let listener = self
            .listener
            .as_ref()
            .ok_or_else(|| auth_error("Paste the authorization code shown by Onshape."))?;
        let deadline = Instant::now() + timeout.min(Duration::from_secs(120));
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err(auth_error("Onshape sign-in canceled."));
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // BSD sockets may inherit the listener's nonblocking mode.
                    if stream.set_nonblocking(false).is_err()
                        || stream
                            .set_read_timeout(Some(Duration::from_millis(250)))
                            .is_err()
                        || stream
                            .set_write_timeout(Some(Duration::from_millis(250)))
                            .is_err()
                    {
                        continue;
                    }
                    let mut bytes = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while bytes.len() < 8192
                        && !bytes.windows(4).any(|w| w == b"\r\n\r\n")
                        && Instant::now() < deadline
                        && !cancel.load(Ordering::Relaxed)
                    {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => bytes.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                        }
                    }
                    if cancel.load(Ordering::Relaxed) {
                        return Err(auth_error("Onshape sign-in canceled."));
                    }
                    let request = String::from_utf8_lossy(&bytes);
                    let target = request
                        .lines()
                        .next()
                        .and_then(|s| s.strip_prefix("GET "))
                        .and_then(|s| s.split_whitespace().next())
                        .unwrap_or_default();
                    let parsed = url::Url::parse(&format!("http://localhost{target}"));
                    let mut provider_error = false;
                    let result = parsed
                        .ok()
                        .filter(|u| {
                            u.path() == "/callback" && bytes.windows(4).any(|w| w == b"\r\n\r\n")
                        })
                        .ok_or_else(|| {
                            auth_error("Onshape sign-in callback was not recognized; reconnect.")
                        })
                        .and_then(|u| {
                            let pairs: Vec<_> = u.query_pairs().collect();
                            if pairs.iter().filter(|(k, _)| k == "state").count() != 1
                                || !pairs
                                    .iter()
                                    .any(|(k, v)| k == "state" && v == self.state.as_str())
                            {
                                return Err(auth_error(
                                    "Onshape sign-in state did not match; reconnect.",
                                ));
                            }
                            // Only an error with our state ends the authorization attempt.
                            if pairs.iter().any(|(k, _)| k == "error") {
                                provider_error = true;
                                return Err(auth_error(
                                    "Onshape sign-in was not approved; reconnect.",
                                ));
                            }
                            if pairs.iter().filter(|(k, _)| k == "code").count() != 1 {
                                return Err(auth_error(
                                    "Onshape sign-in was not approved; reconnect.",
                                ));
                            }
                            checked_code(
                                pairs
                                    .iter()
                                    .find(|(k, _)| k == "code")
                                    .map(|(_, v)| v.as_ref())
                                    .unwrap_or_default(),
                            )
                        });
                    let body = if result.is_ok() {
                        "Connected, you can close this tab"
                    } else {
                        "Sign-in failed. Return to Dutchman and reconnect."
                    };
                    let _ = write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                    if result.is_ok() || provider_error {
                        return result;
                    }
                    // Ignore preconnects, unrelated requests, and callbacks for other states.
                }
                // The listener is nonblocking; keep checking cancellation and the deadline.
                Err(_) => std::thread::sleep(Duration::from_millis(25)),
            }
        }
        Err(auth_error(
            "Onshape sign-in timed out after two minutes; reconnect.",
        ))
    }
}
fn checked_code(code: &str) -> Result<String> {
    let code = code.trim();
    if code.is_empty() || code.len() > 4096 || code.chars().any(char::is_control) {
        return Err(auth_error(
            "Paste the authorization code from Onshape and retry.",
        ));
    }
    Ok(code.to_owned())
}

/// Contains secrets; deliberately has no Debug implementation.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub token_type: String,
    pub scope: Option<String>,
}
impl Tokens {
    pub fn exchange(code: &str, redirect_uri: &str) -> Result<Self> {
        Self::relay(
            "token",
            serde_json::json!({"code":code,"redirect_uri":redirect_uri}),
        )
    }
    pub fn refresh(&self) -> Result<Self> {
        Self::relay(
            "refresh",
            serde_json::json!({"refresh_token":self.refresh_token}),
        )
    }
    fn relay(action: &str, body: serde_json::Value) -> Result<Self> {
        let base = std::env::var("DUTCHMAN_ONSHAPE_AUTH_RELAY")
            .unwrap_or_else(|_| "https://auth.dutchmancad.xyz/onshape".into());
        Self::relay_at(&base, action, body)
    }
    fn relay_at(base: &str, action: &str, body: serde_json::Value) -> Result<Self> {
        let base = base.trim_end_matches('/');
        let namespace = if base.ends_with("/onshape") {
            base.to_owned()
        } else {
            format!("{base}/onshape")
        };
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(30))
            .build();
        let response = match agent
            .post(&format!("{namespace}/{action}"))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
        {
            Ok(r) => r,
            Err(ureq::Error::Status(503, _)) => return Err(auth_error(NOT_AVAILABLE)),
            Err(_) => {
                return Err(auth_error(
                    "Could not complete Onshape sign-in. Reconnect, or use API keys.",
                ))
            }
        };
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|_| auth_error("Could not read sign-in response; reconnect."))?;
        if bytes.len() > 65536 {
            return Err(auth_error("Sign-in response was too large; reconnect."));
        }
        let mut tokens: Self = serde_json::from_slice(&bytes)
            .map_err(|_| auth_error("Could not read sign-in response; reconnect."))?;
        tokens.access_token = tokens.access_token.trim().to_owned();
        super::BearerToken::new(tokens.access_token.clone())?;
        if !tokens.token_type.eq_ignore_ascii_case("bearer")
            || tokens.refresh_token.is_empty()
            || tokens.refresh_token.len() > 16384
        {
            return Err(auth_error(
                "Onshape sign-in response is missing tokens; reconnect.",
            ));
        }
        Ok(tokens)
    }
}

/// Storage seam: tests supply memory stores and never contact a real keychain.
pub trait TokenBackend {
    fn load(&self) -> Result<Option<String>>;
    fn save(&self, text: &str) -> Result<()>;
    fn forget(&self) -> Result<()>;
}
pub struct TokenStore {
    pub system: Box<dyn TokenBackend>,
    pub file: Box<dyn TokenBackend>,
}
struct Keychain;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
impl TokenBackend for Keychain {
    fn load(&self) -> Result<Option<String>> {
        match token_entry()?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(storage_error()),
        }
    }
    fn save(&self, text: &str) -> Result<()> {
        token_entry()?
            .set_password(text)
            .map_err(|_| storage_error())
    }
    fn forget(&self) -> Result<()> {
        match token_entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(storage_error()),
        }
    }
}
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn token_entry() -> Result<keyring::Entry> {
    keyring::Entry::new("dutchman-onshape", "oauth").map_err(|_| storage_error())
}
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
impl TokenBackend for Keychain {
    fn load(&self) -> Result<Option<String>> {
        Err(storage_error())
    }
    fn save(&self, _: &str) -> Result<()> {
        Err(storage_error())
    }
    fn forget(&self) -> Result<()> {
        Err(storage_error())
    }
}
fn storage_error() -> Error {
    auth_error("Could not access saved Onshape sign-in. Reconnect, or check your credential store and settings folder.")
}
struct NoFile;
impl TokenBackend for NoFile {
    fn load(&self) -> Result<Option<String>> {
        Ok(None)
    }
    fn save(&self, _: &str) -> Result<()> {
        Err(storage_error())
    }
    fn forget(&self) -> Result<()> {
        Ok(())
    }
}
struct TokenFile(std::path::PathBuf);
impl TokenBackend for TokenFile {
    fn load(&self) -> Result<Option<String>> {
        if !self.0.try_exists().map_err(|_| storage_error())? {
            return Ok(None);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let fd = rustix::fs::open(
                &self.0,
                rustix::fs::OFlags::RDONLY
                    | rustix::fs::OFlags::NOFOLLOW
                    | rustix::fs::OFlags::NONBLOCK
                    | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty(),
            )
            .map_err(|_| storage_error())?;
            let file = std::fs::File::from(fd);
            let meta = file.metadata().map_err(|_| storage_error())?;
            if !meta.is_file()
                || meta.mode() & 0o7777 != 0o600
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.len() > 65536
            {
                return Err(storage_error());
            }
            let mut bytes = Vec::new();
            file.take(65537)
                .read_to_end(&mut bytes)
                .map_err(|_| storage_error())?;
            if bytes.len() > 65536 {
                return Err(storage_error());
            }
            String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| storage_error())
        }
        #[cfg(not(unix))]
        {
            Err(storage_error())
        }
    }
    fn save(&self, text: &str) -> Result<()> {
        #[cfg(unix)]
        {
            let parent = self.0.parent().ok_or_else(storage_error)?;
            super::private_dir(parent)?;
            super::private_write(&self.0, text.as_bytes())
        }
        #[cfg(not(unix))]
        {
            let _ = text;
            Err(storage_error())
        }
    }
    fn forget(&self) -> Result<()> {
        match std::fs::remove_file(&self.0) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(storage_error()),
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTokens {
    tokens: Tokens,
    expires_at: u64,
}
/// A managed credential with a stable cache identity across refreshes.
pub struct Credential {
    saved: std::cell::RefCell<SavedTokens>,
    retired: std::cell::RefCell<Vec<String>>,
    store: TokenStore,
    pub(super) source: super::Source,
    identity: String,
    relay: String,
}
impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OAuthCredential(hidden)")
    }
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl TokenStore {
    pub fn system() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute());
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".config")));
        let file: Box<dyn TokenBackend> = match config {
            Some(config) => Box::new(TokenFile(config.join("dutchman/onshape-oauth.json"))),
            None => Box::new(NoFile),
        };
        Self {
            system: Box::new(Keychain),
            file,
        }
    }
    /// Returns true when fallback storage was needed; show this warning to the user.
    pub fn save(&self, tokens: Tokens) -> Result<bool> {
        let expires_at = now().saturating_add(tokens.expires_in);
        self.save_record(&SavedTokens { tokens, expires_at })
    }
    fn save_record(&self, saved: &SavedTokens) -> Result<bool> {
        let text = serde_json::to_string(saved).map_err(|_| storage_error())?;
        if text.len() > 65536 {
            return Err(storage_error());
        }
        if self.system.save(&text).is_ok() {
            self.file.forget()?;
            Ok(false)
        } else {
            self.file.save(&text)?;
            // A rotated token in the fallback must not be shadowed by an older keychain entry.
            let _ = self.system.forget();
            Ok(true)
        }
    }
    pub fn load(self) -> Result<Option<Credential>> {
        let (text, source) = match self.system.load() {
            Ok(Some(s)) => (Some(s), super::Source::SystemStore),
            _ => (self.file.load()?, super::Source::PrivateFile),
        };
        text.map(|s| {
            let mut saved: SavedTokens = serde_json::from_str(&s).map_err(|_| storage_error())?;
            saved.tokens.access_token = saved.tokens.access_token.trim().to_owned();
            super::BearerToken::new(saved.tokens.access_token.clone())?;
            let identity = super::hash(format!("oauth:{}", saved.tokens.refresh_token).as_bytes());
            Ok(Credential {
                saved: std::cell::RefCell::new(saved),
                retired: std::cell::RefCell::new(Vec::new()),
                store: self,
                source,
                identity,
                relay: std::env::var("DUTCHMAN_ONSHAPE_AUTH_RELAY")
                    .unwrap_or_else(|_| "https://auth.dutchmancad.xyz/onshape".into()),
            })
        })
        .transpose()
    }
    pub fn forget(&self) -> Result<()> {
        let file = self.file.forget();
        if self.system.forget().is_err() && matches!(self.system.load(), Ok(Some(_))) {
            return Err(storage_error());
        }
        file
    }
}
pub const FALLBACK_WARNING: &str = "The system credential store is unavailable. Onshape tokens were saved in an owner-only file in your Dutchman settings folder.";
impl Credential {
    pub(super) fn authorization(&self) -> String {
        format!("Bearer {}", self.saved.borrow().tokens.access_token)
    }
    pub(super) fn scope(&self) -> String {
        self.identity.clone()
    }
    pub(super) fn check_bytes(&self, bytes: &[u8]) -> Result<()> {
        let saved = self.saved.borrow();
        let retired = self.retired.borrow();
        for token in [&saved.tokens.access_token, &saved.tokens.refresh_token]
            .into_iter()
            .chain(retired.iter())
        {
            if token.is_empty() || bytes.windows(token.len()).any(|w| w == token.as_bytes()) {
                return Err(Error::new(
                    ErrorKind::Privacy,
                    "Onshape returned credential material; nothing was saved. Reconnect.",
                ));
            }
        }
        Ok(())
    }
    pub fn refresh(&self) -> Result<()> {
        if self.retired.borrow().len() >= 32 {
            return Err(auth_error(
                "Onshape repeatedly rejected sign-in. Reconnect before fetching again.",
            ));
        }
        let tokens = Tokens::relay_at(&self.relay, "refresh", serde_json::json!({"refresh_token":self.saved.borrow().tokens.refresh_token})).map_err(|error| if error.message == NOT_AVAILABLE { error } else { auth_error("Onshape sign-in expired. Reconnect using Connect Onshape or `dutchman onshape login`.") })?;
        let saved = SavedTokens {
            expires_at: now().saturating_add(tokens.expires_in),
            tokens,
        };
        self.store.save_record(&saved)?;
        {
            let previous = self.saved.borrow();
            self.retired.borrow_mut().extend([
                previous.tokens.access_token.clone(),
                previous.tokens.refresh_token.clone(),
            ]);
        }
        *self.saved.borrow_mut() = saved;
        Ok(())
    }
    pub(super) fn prepare(&self) -> Result<()> {
        if self.saved.borrow().expires_at <= now().saturating_add(30) {
            self.refresh()?;
        }
        Ok(())
    }
}

/// Default browser adapter. Tests inject their own opener using the authorization URL.
pub fn open_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let result = dutchman_launcher::visible_command("open").arg(url).spawn();
    #[cfg(windows)]
    let result = dutchman_launcher::visible_command("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let result = dutchman_launcher::visible_command("xdg-open")
        .arg(url)
        .spawn();
    result
        .map(|mut child| {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        })
        .map_err(|_| {
            auth_error(
                "Could not open your browser. Open the sign-in link manually, or use API keys.",
            )
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    #[test]
    fn refuses_missing_client_and_supports_oob() {
        assert_eq!(
            Authorization::with_client(None, []).err().unwrap().message,
            "Sign-in with Onshape is coming soon. Use API keys for now: run `dutchman onshape login --api-keys`."
        );
        let flow = Authorization::with_client(Some("synthetic-client"), []).unwrap();
        assert!(flow.is_oob());
        assert_eq!(
            flow.pasted_code(" synthetic-code ").unwrap(),
            "synthetic-code"
        );
        assert!(flow.url.contains("OAuth2Read"));
        assert!(!flow.url.contains("secret"));
    }
    #[test]
    fn busy_port_cancel_timeout_and_state_mismatch() {
        let busy = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = busy.local_addr().unwrap().port();
        let flow = Authorization::with_client(Some("synthetic"), [port, 0]).unwrap();
        assert!(!flow.is_oob());
        assert_ne!(
            flow.redirect_uri,
            format!("http://localhost:{port}/callback")
        );
        assert!(flow
            .wait(&AtomicBool::new(true), Duration::from_secs(1))
            .unwrap_err()
            .message
            .contains("canceled"));
        assert!(flow
            .wait(&AtomicBool::new(false), Duration::ZERO)
            .unwrap_err()
            .message
            .contains("timed out"));
        let uri = flow.redirect_uri.clone();
        let request = std::thread::spawn(move || {
            let url = url::Url::parse(&uri).unwrap();
            let mut stream =
                std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, url.port().unwrap()))
                    .unwrap();
            stream
                .write_all(
                    b"GET /callback?code=synthetic&state=wrong HTTP/1.1\r\nHost: localhost\r\n\r\n",
                )
                .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.contains("Sign-in failed"));
        });
        assert!(flow
            .wait(&AtomicBool::new(false), Duration::from_secs(2))
            .unwrap_err()
            .message
            .contains("timed out"));
        request.join().unwrap();
    }
    #[test]
    fn busy_port_cancel_and_timeout() {
        let busy = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = busy.local_addr().unwrap().port();
        let flow = Authorization::with_client(Some("synthetic"), [port, 0]).unwrap();
        assert!(!flow.is_oob());
        assert_ne!(
            flow.redirect_uri,
            format!("http://localhost:{port}/callback")
        );
        assert!(flow
            .wait(&AtomicBool::new(true), Duration::from_secs(1))
            .unwrap_err()
            .message
            .contains("canceled"));
        assert!(flow
            .wait(&AtomicBool::new(false), Duration::ZERO)
            .unwrap_err()
            .message
            .contains("timed out"));
    }

    fn callback_request(port: u16, target: Option<&str>) -> String {
        let mut stream =
            std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        if let Some(target) = target {
            write!(stream, "GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        } else {
            stream.shutdown(std::net::Shutdown::Write).unwrap();
        }
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn stray_connections_do_not_consume_the_real_callback() {
        for stray in [
            None,
            Some("/favicon.ico"),
            Some("/callback?code=synthetic&state=wrong"),
            Some("/callback?state=wrong&error=access_denied"),
        ] {
            let flow = Authorization::with_client(Some("synthetic"), [0]).unwrap();
            let port = url::Url::parse(&flow.redirect_uri).unwrap().port().unwrap();
            let target = format!("/callback?code=synthetic-code&state={}", flow.state);
            let request = std::thread::spawn(move || {
                assert!(callback_request(port, stray).contains("Sign-in failed"));
                assert!(callback_request(port, Some(&target)).contains("Connected"));
            });
            assert_eq!(
                flow.wait(&AtomicBool::new(false), Duration::from_secs(5))
                    .unwrap(),
                "synthetic-code"
            );
            request.join().unwrap();
        }
    }

    #[test]
    fn matching_provider_denial_ends_the_wait() {
        let flow = Authorization::with_client(Some("synthetic"), [0]).unwrap();
        let port = url::Url::parse(&flow.redirect_uri).unwrap().port().unwrap();
        let target = format!("/callback?error=access_denied&state={}", flow.state);
        let request = std::thread::spawn(move || {
            assert!(callback_request(port, Some(&target)).contains("Sign-in failed"));
        });
        assert!(flow
            .wait(&AtomicBool::new(false), Duration::from_secs(5))
            .unwrap_err()
            .message
            .contains("not approved"));
        request.join().unwrap();
    }

    #[test]
    fn stray_callback_still_times_out() {
        let flow = Authorization::with_client(Some("synthetic"), [0]).unwrap();
        let port = url::Url::parse(&flow.redirect_uri).unwrap().port().unwrap();
        let request = std::thread::spawn(move || {
            assert!(
                callback_request(port, Some("/callback?code=synthetic&state=wrong"))
                    .contains("Sign-in failed")
            );
        });
        assert!(flow
            .wait(&AtomicBool::new(false), Duration::from_secs(1))
            .unwrap_err()
            .message
            .contains("timed out"));
        request.join().unwrap();
    }
    struct Unavailable;
    impl TokenBackend for Unavailable {
        fn load(&self) -> Result<Option<String>> {
            Err(storage_error())
        }
        fn save(&self, _: &str) -> Result<()> {
            Err(storage_error())
        }
        fn forget(&self) -> Result<()> {
            Err(storage_error())
        }
    }
    #[derive(Default)]
    struct Memory(std::cell::RefCell<Option<String>>);
    impl TokenBackend for Memory {
        fn load(&self) -> Result<Option<String>> {
            Ok(self.0.borrow().clone())
        }
        fn save(&self, text: &str) -> Result<()> {
            *self.0.borrow_mut() = Some(text.to_owned());
            Ok(())
        }
        fn forget(&self) -> Result<()> {
            *self.0.borrow_mut() = None;
            Ok(())
        }
    }
    #[test]
    fn system_storage_round_trip_and_forget() {
        let store = TokenStore {
            system: Box::new(Memory::default()),
            file: Box::new(Unavailable),
        };
        // A successful system save removes any fallback record.
        let store = TokenStore {
            file: Box::new(Memory::default()),
            ..store
        };
        assert!(!store
            .save(Tokens {
                access_token: "synthetic-access".into(),
                refresh_token: "synthetic-refresh".into(),
                expires_in: 3600,
                token_type: "Bearer".into(),
                scope: None,
            })
            .unwrap());
        let credential = store.load().unwrap().unwrap();
        assert_eq!(credential.source, super::super::Source::SystemStore);
        assert_eq!(credential.authorization(), "Bearer synthetic-access");
        assert!(credential.check_bytes(b"synthetic-refresh").is_err());
        credential.store.forget().unwrap();
        assert!(credential.store.load().unwrap().is_none());
    }

    #[test]
    fn fallback_replaces_stale_system_tokens_when_save_fails() {
        struct FailingSave(Memory);
        impl TokenBackend for FailingSave {
            fn load(&self) -> Result<Option<String>> {
                self.0.load()
            }
            fn save(&self, _: &str) -> Result<()> {
                Err(storage_error())
            }
            fn forget(&self) -> Result<()> {
                self.0.forget()
            }
        }
        let old = SavedTokens {
            tokens: Tokens {
                access_token: "old-access".into(),
                refresh_token: "old-refresh".into(),
                expires_in: 3600,
                token_type: "Bearer".into(),
                scope: None,
            },
            expires_at: now().saturating_add(3600),
        };
        let store = TokenStore {
            system: Box::new(FailingSave(Memory(std::cell::RefCell::new(Some(
                serde_json::to_string(&old).unwrap(),
            ))))),
            file: Box::new(Memory::default()),
        };
        assert!(store
            .save(Tokens {
                access_token: "replacement-access".into(),
                refresh_token: "replacement-refresh".into(),
                expires_in: 3600,
                token_type: "Bearer".into(),
                scope: None,
            })
            .unwrap());
        assert!(store.system.load().unwrap().is_none());
        let credential = store.load().unwrap().unwrap();
        assert_eq!(credential.source, super::super::Source::PrivateFile);
        assert_eq!(credential.authorization(), "Bearer replacement-access");
        assert_eq!(
            credential.saved.borrow().tokens.refresh_token,
            "replacement-refresh"
        );
    }

    #[test]
    fn expired_tokens_refresh_before_use_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let store = mock_store(dir.path().join("tokens"));
        store
            .save(Tokens {
                access_token: "synthetic-access".into(),
                refresh_token: "synthetic-refresh".into(),
                expires_in: 0,
                token_type: "Bearer".into(),
                scope: None,
            })
            .unwrap();
        let mut credential = store.load().unwrap().unwrap();
        let identity = credential.scope();
        let (base, task) = relay_server(
            200,
            r#"{"access_token":"replacement-access","refresh_token":"replacement-refresh","expires_in":3600,"token_type":"Bearer"}"#,
        );
        credential.relay = base;
        credential.prepare().unwrap();
        task.join().unwrap();
        assert_eq!(credential.authorization(), "Bearer replacement-access");
        assert_eq!(credential.scope(), identity);
        assert!(credential.check_bytes(b"synthetic-access").is_err());
        let reloaded = credential.store.load().unwrap().unwrap();
        assert_eq!(reloaded.authorization(), "Bearer replacement-access");
    }

    fn mock_store(path: std::path::PathBuf) -> TokenStore {
        #[cfg(unix)]
        let file: Box<dyn TokenBackend> = Box::new(TokenFile(path));
        #[cfg(not(unix))]
        let file: Box<dyn TokenBackend> = {
            let _ = path;
            Box::new(Memory::default())
        };
        TokenStore {
            system: Box::new(Unavailable),
            file,
        }
    }
    #[test]
    #[cfg(unix)]
    fn fallback_and_logout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokens.json");
        let store = TokenStore {
            system: Box::new(Unavailable),
            file: Box::new(TokenFile(path.clone())),
        };
        assert!(store
            .save(Tokens {
                access_token: " \r\nsynthetic-access \n".into(),
                refresh_token: "synthetic-refresh".into(),
                expires_in: 3600,
                token_type: "Bearer".into(),
                scope: Some("OAuth2Read".into())
            })
            .unwrap());
        let credential = store.load().unwrap().unwrap();
        assert_eq!(credential.authorization(), "Bearer synthetic-access");
        credential.store.forget().unwrap();
        assert!(!path.exists());
    }
    fn relay_server(status: u16, body: &str) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let body = body.to_owned();
        let task = std::thread::spawn(move || {
            let mut stream = crate::test_support::accept_blocking(
                &listener,
                Instant::now() + Duration::from_secs(10),
            )
            .unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut byte = [0u8; 1];
            while !bytes.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                bytes.extend(byte);
                assert!(bytes.len() < 8192);
            }
            let headers = String::from_utf8(bytes).unwrap();
            assert!(
                headers.starts_with("POST /onshape/token ")
                    || headers.starts_with("POST /onshape/refresh ")
            );
            let length: usize = headers
                .lines()
                .find_map(|l| {
                    l.split_once(':')
                        .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                        .map(|(_, v)| v.trim().parse().unwrap())
                })
                .unwrap();
            let mut request = vec![0; length];
            stream.read_exact(&mut request).unwrap();
            assert!(serde_json::from_slice::<serde_json::Value>(&request).is_ok());
            write!(
                stream,
                "HTTP/1.1 {status} Mock\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        (base, task)
    }
    #[test]
    fn relay_unavailable_explains_api_keys() {
        let (base, task) = relay_server(503, r#"{"error":"not_configured"}"#);
        let error = Tokens::relay_at(
            &base,
            "token",
            serde_json::json!({"code":"synthetic","redirect_uri":OOB}),
        )
        .err()
        .unwrap();
        assert!(error.message.contains("not available yet"));
        assert!(error.message.contains("API keys"));
        task.join().unwrap();
    }
    #[test]
    fn unauthorized_refreshes_once_and_failure_requests_reconnect() {
        use crate::onshape::{HttpClient, Request, Response};
        struct Document {
            calls: usize,
            origin: String,
            client: crate::onshape::NetworkClient,
        }
        impl HttpClient for Document {
            fn send(&mut self, request: &Request) -> Result<Response> {
                self.calls += 1;
                assert_eq!(
                    request.headers.get("Authorization").unwrap(),
                    if self.calls == 1 {
                        "Bearer synthetic-access"
                    } else {
                        "Bearer replacement-access"
                    }
                );
                self.client.send_to(request, &self.origin)
            }
        }
        for status in [200, 400, 503] {
            for always_denied in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let store = mock_store(dir.path().join("tokens"));
                store
                    .save(Tokens {
                        access_token: "synthetic-access".into(),
                        refresh_token: "synthetic-refresh".into(),
                        expires_in: 3600,
                        token_type: "Bearer".into(),
                        scope: None,
                    })
                    .unwrap();
                let mut credential = store.load().unwrap().unwrap();
                let (base, task) = relay_server(
                    status,
                    r#"{"access_token":"replacement-access","refresh_token":"replacement-refresh","expires_in":3600,"token_type":"Bearer"}"#,
                );
                credential.relay = base;
                let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
                listener.set_nonblocking(true).unwrap();
                let origin = format!("http://{}", listener.local_addr().unwrap());
                let count = if status != 200 { 1 } else { 2 };
                let document_task = std::thread::spawn(move || {
                    for call in 0..count {
                        let mut stream = crate::test_support::accept_blocking(
                            &listener,
                            Instant::now() + Duration::from_secs(10),
                        )
                        .unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        let mut headers = Vec::new();
                        let mut byte = [0; 1];
                        while !headers.ends_with(b"\r\n\r\n") {
                            stream.read_exact(&mut byte).unwrap();
                            headers.extend(byte);
                            assert!(headers.len() < 8192);
                        }
                        let headers = String::from_utf8(headers).unwrap();
                        assert!(headers.starts_with("GET /document "));
                        assert!(headers.contains(if call == 0 {
                            "Bearer synthetic-access"
                        } else {
                            "Bearer replacement-access"
                        }));
                        let reply_status = if call == 0 || always_denied { 401 } else { 200 };
                        write!(stream,"HTTP/1.1 {reply_status} Mock\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    }
                });
                let mut document = Document {
                    calls: 0,
                    origin,
                    client: Default::default(),
                };
                let result = {
                    let mut session = super::super::http::Session {
                        assembly_step: false,
                        origin: format!("https://{}", super::super::DEFAULT_HOST),
                        client: &mut document,
                        credentials: super::super::auth::Auth::Managed(&credential),
                        calls: 0,
                        max_calls: 3,
                        auto: false,
                        progress: None,
                        needed: None,
                    };
                    session.request("GET", "/document", "", b"")
                };
                task.join().unwrap();
                document_task.join().unwrap();
                assert!(credential.check_bytes(b"synthetic-access").is_err());
                assert!(credential.check_bytes(b"synthetic-refresh").is_err());
                if status == 503 {
                    assert_eq!(result.err().unwrap().message, NOT_AVAILABLE);
                } else if status != 200 || always_denied {
                    assert!(result.err().unwrap().message.contains("Reconnect"));
                } else {
                    assert_eq!(result.unwrap().status, 200);
                }
                assert_eq!(document.calls, if status != 200 { 1 } else { 2 });
            }
        }
    }
    #[test]
    fn browser_callback_relay_storage_and_bundle_end_to_end() {
        use crate::onshape::{
            fetch_authenticated, DocumentUrl, FetchAuth, HttpClient, NetworkClient, Request,
            Response,
        };
        let flow = Authorization::with_client(Some("synthetic-client"), [0]).unwrap();
        let authorize = url::Url::parse(&flow.url).unwrap();
        let state = authorize
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let uri = url::Url::parse(&flow.redirect_uri).unwrap();
        let mock_oauth = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        mock_oauth.set_nonblocking(true).unwrap();
        let oauth_address = mock_oauth.local_addr().unwrap();
        let authorize_path = format!("{}?{}", authorize.path(), authorize.query().unwrap());
        let oauth_server = std::thread::spawn(move || {
            let mut stream = crate::test_support::accept_blocking(
                &mock_oauth,
                Instant::now() + Duration::from_secs(10),
            )
            .unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.extend(byte);
                assert!(request.len() < 8192);
            }
            let request = String::from_utf8(request).unwrap();
            assert!(request.contains("scope=OAuth2Read"));
            assert!(request.contains("response_type=code"));
            assert!(request.contains("client_id=synthetic-client"));
            write!(stream, "HTTP/1.1 302 Found\r\nLocation: {uri}?code=synthetic-code&state={state}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let browser = std::thread::spawn(move || {
            let mut stream = std::net::TcpStream::connect(oauth_address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                stream,
                "GET {authorize_path} HTTP/1.1\r\nHost: localhost\r\n\r\n"
            )
            .unwrap();
            let mut redirect = String::new();
            stream.read_to_string(&mut redirect).unwrap();
            let location = redirect
                .lines()
                .find_map(|line| line.strip_prefix("Location: "))
                .unwrap();
            let callback = url::Url::parse(location).unwrap();
            let mut stream = std::net::TcpStream::connect((
                std::net::Ipv4Addr::LOCALHOST,
                callback.port().unwrap(),
            ))
            .unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                stream,
                "GET {}?{} HTTP/1.1\r\nHost: localhost\r\n\r\n",
                callback.path(),
                callback.query().unwrap()
            )
            .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            assert!(response.contains("Connected, you can close this tab"));
        });
        let code = flow
            .wait(&AtomicBool::new(false), Duration::from_secs(5))
            .unwrap();
        browser.join().unwrap();
        oauth_server.join().unwrap();
        let (base, relay) = relay_server(
            200,
            r#"{"access_token":"synthetic-access","refresh_token":"synthetic-refresh","expires_in":3600,"token_type":"Bearer","scope":"OAuth2Read"}"#,
        );
        let tokens = Tokens::relay_at(
            &base,
            "token",
            serde_json::json!({"code":code,"redirect_uri":flow.redirect_uri}),
        )
        .unwrap();
        relay.join().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = mock_store(dir.path().join("tokens"));
        store.save(tokens).unwrap();
        let auth = FetchAuth::OAuth(store.load().unwrap().unwrap());
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        struct Documents {
            client: NetworkClient,
            origin: String,
        }
        impl HttpClient for Documents {
            fn send(&mut self, request: &Request) -> Result<Response> {
                self.client.send_to(request, &self.origin)
            }
        }
        let mut documents = Documents {
            client: Default::default(),
            origin: format!("http://{}", listener.local_addr().unwrap()),
        };
        let did = "111111111111111111111111";
        let vid = "222222222222222222222222";
        let mid = "333333333333333333333333";
        let eid = "444444444444444444444444";
        let server = std::thread::spawn(move || {
            // Assembly tabs reject the initial Part Studio features probe.
            for (status, body) in [
                (404, serde_json::json!({})),
                (200, serde_json::json!({"microversion":mid})),
                (200, serde_json::json!({"name":"Synthetic assembly"})),
                (
                    200,
                    serde_json::json!([{"id":eid,"elementType":"ASSEMBLY","name":"Synthetic tab"}]),
                ),
                (
                    200,
                    serde_json::json!({"rootAssembly":{"instances":[],"occurrences":[]}}),
                ),
                (200, serde_json::json!({"features":[]})),
            ] {
                let mut stream = crate::test_support::accept_blocking(
                    &listener,
                    Instant::now() + Duration::from_secs(10),
                )
                .unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut headers = Vec::new();
                let mut byte = [0; 1];
                while !headers.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    headers.extend(byte);
                    assert!(headers.len() < 8192);
                }
                assert!(String::from_utf8(headers)
                    .unwrap()
                    .contains("Bearer synthetic-access"));
                let body = body.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status} Mock\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let source = DocumentUrl::parse(
            &format!("https://cad.onshape.com/documents/{did}/v/{vid}/e/{eid}"),
            None,
        )
        .unwrap();
        let output = dir.path().join("synthetic.onshape-bundle");
        let cache = dir.path().join("cache");
        assert_eq!(
            fetch_authenticated(&mut documents, &auth, &source, &output, &cache, 6)
                .unwrap()
                .calls,
            6
        );
        server.join().unwrap();
        assert!(output.is_file());
        assert_eq!(
            fetch_authenticated(&mut documents, &auth, &source, &output, &cache, 0)
                .unwrap()
                .calls,
            0
        );
    }
    #[test]
    fn cache_only_does_not_refresh_expired_sign_in() {
        struct NoRequests;
        impl crate::onshape::HttpClient for NoRequests {
            fn send(&mut self, _: &crate::onshape::Request) -> Result<crate::onshape::Response> {
                panic!("cache-only must not send requests")
            }
        }
        let credential = Credential {
            saved: std::cell::RefCell::new(SavedTokens {
                expires_at: 0,
                tokens: Tokens {
                    access_token: "synthetic-access".into(),
                    refresh_token: "synthetic-refresh".into(),
                    expires_in: 0,
                    token_type: "Bearer".into(),
                    scope: None,
                },
            }),
            retired: std::cell::RefCell::new(Vec::new()),
            store: TokenStore {
                system: Box::new(Unavailable),
                file: Box::new(Unavailable),
            },
            source: super::super::Source::SystemStore,
            identity: "synthetic".into(),
            relay: String::new(),
        };
        let mut client = NoRequests;
        let mut session = super::super::http::Session {
            assembly_step: false,
            origin: format!("https://{}", super::super::DEFAULT_HOST),
            client: &mut client,
            credentials: super::super::auth::Auth::Managed(&credential),
            calls: 0,
            max_calls: 0,
            auto: false,
            progress: None,
            needed: None,
        };
        assert_eq!(
            session
                .request("GET", "/document", "", b"")
                .err()
                .unwrap()
                .kind,
            ErrorKind::Budget
        );
    }
}
