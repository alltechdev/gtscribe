//! WebSocket relay for browsers.
//!
//! A web page cannot call the Google endpoint itself (cross-origin rules), so
//! it streams microphone audio here and gets results back:
//!
//! * client → server, binary: raw s16le 16 kHz mono PCM, any chunk size
//! * client → server, text `finish`: no more audio, send the final result
//! * client → server, text `cancel` (or closing the socket): abort
//! * with auto-stop on, the server finishes by itself when the speaker stops
//! * server → client, text JSON: `{"type":"partial","text":…}` (with
//!   `settled_words`, and `audio_seconds` when the service says how far
//!   into the audio the result reaches),
//!   `{"type":"final","text":…}` or `{"type":"error","message":…}`
//! * when a session fails after partial results were shown (the connection
//!   stalls or drops before the final result), the error also carries
//!   `"partial":…`, the last partial text exactly as it was sent. It is
//!   unconfirmed: never a final result, but better kept on screen than lost
//!
//! With formatting enabled the records also carry `raw_text`.

pub mod ws;

use gtscribe_core::{Options, StreamingSession};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The test page and browser client served at `/` and `/gtscribe.js`.
pub const PAGE: &str = include_str!("../web/index.html");
pub const CLIENT_JS: &str = include_str!("../web/gtscribe.js");

#[derive(Clone, Debug)]
pub struct Config {
    /// Origins allowed to open a session (`https://forum.example`). Empty
    /// allows any origin: only sensible on localhost.
    pub allowed_origins: Vec<String>,
    /// Sessions running at once; further ones are refused with 503.
    pub max_sessions: usize,
    /// Sessions running at once from one visitor (an IPv4 address, or an
    /// IPv6 /64); 0 for no limit. For a relay open to the public.
    pub max_sessions_per_visitor: usize,
    /// Seconds of sessions one visitor may use in any hour; 0 for no
    /// limit. A session is cut to what is left of it.
    pub seconds_per_visitor_per_hour: u64,
    /// Take the visitor's address from the last `X-Forwarded-For` entry
    /// when the connection comes from this machine or a private address (a
    /// reverse proxy here, or in a container, in front of the relay). Off, every visitor behind such a proxy would
    /// share the proxy's address.
    pub behind_proxy: bool,
    /// Secret shared with a site that hands its members passes (`pass=` in
    /// the session URL; see [`pass_valid`]): a session with a valid pass
    /// skips the per-visitor limits.
    pub pass_secret: Option<Vec<u8>>,
    /// Members (by the site's user ID in their pass) refused a session.
    pub blocked_members: Vec<u64>,
    /// Sessions running at once for one member; 0 for no limit.
    pub max_sessions_per_member: usize,
    /// Longest session, in seconds.
    pub max_seconds: u64,
    /// Close a session that sends nothing for this long.
    pub idle_seconds: u64,
    /// Capitalize sentences in results.
    pub format: bool,
    /// Add punctuation automatically: to the final result, and to partial
    /// results as it settles (`gtscribe_auto::LivePunctuator`: no marks on
    /// the newest words, none taken back while the words stay).
    pub punctuate: bool,
    /// Apply certain grammar fixes to the final result ("they was" becomes
    /// "they were"). Can change words.
    pub grammar: bool,
    /// Leave out of the final result words said but not meant: stutters,
    /// restarts, "you know" and "I mean" as fillers
    /// (`gtscribe_grammar::clean`). English only; changes words.
    pub clean: bool,
    /// Finish a session by itself once speech is followed by this many
    /// seconds of quiet (0 disables; the page then has to send `finish`).
    pub auto_stop_seconds: f64,
    /// Largest recording accepted by `POST /transcribe`, in bytes.
    pub max_upload_bytes: u64,
    /// Punctuation for other languages than English, by language ("es",
    /// "de": the locale up to its first `_`), used with `punctuate` when a
    /// client asks for a locale of that language. Without one, another
    /// language gets its sentence starts capitalized and nothing more.
    pub languages: std::collections::HashMap<String, Arc<gtscribe_auto::Language>>,
    /// Settings for the upstream recognition session.
    pub upstream: Options,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            allowed_origins: Vec::new(),
            max_sessions: 16,
            max_sessions_per_visitor: 0,
            seconds_per_visitor_per_hour: 0,
            pass_secret: None,
            blocked_members: Vec::new(),
            max_sessions_per_member: 0,
            behind_proxy: false,
            max_seconds: 120,
            idle_seconds: 30,
            format: false,
            punctuate: false,
            grammar: false,
            clean: false,
            auto_stop_seconds: 0.0,
            max_upload_bytes: 64 << 20,
            languages: std::collections::HashMap::new(),
            upstream: Options::default(),
        }
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text a partial record shows without `punctuate`: capitalized only.
fn partial_text(
    raw: &str,
    format: bool,
    grammar: bool,
    capitals: gtscribe_text::Capitals,
) -> String {
    if format || grammar {
        sentences(raw, capitals)
    } else {
        raw.to_owned()
    }
}

/// Capitals at sentence starts; the pronoun "I" in English only, the
/// dotted capital in Turkish.
fn sentences(raw: &str, capitals: gtscribe_text::Capitals) -> String {
    gtscribe_text::format_as(raw, gtscribe_text::Format::default(), capitals)
}

fn error_record(message: &str, partial: Option<&str>) -> String {
    match partial {
        Some(p) => format!(
            "{{\"type\":\"error\",\"message\":{},\"partial\":{}}}",
            json_str(message),
            json_str(p)
        ),
        None => format!("{{\"type\":\"error\",\"message\":{}}}", json_str(message)),
    }
}

fn record(
    kind: &str,
    raw: &str,
    format: bool,
    punctuate: bool,
    grammar: bool,
    clean: bool,
    capitals: gtscribe_text::Capitals,
) -> String {
    let english = capitals == gtscribe_text::Capitals::English;
    let clean = clean && english && kind == "final";
    if format || punctuate || grammar || clean {
        let text = if !(format || punctuate || grammar) {
            raw.to_owned()
        } else if kind != "final" || !(punctuate || grammar) || !english {
            sentences(raw, capitals)
        } else if !grammar {
            gtscribe_auto::auto_format(raw)
        } else if punctuate {
            gtscribe_auto::auto_format_corrected(raw)
        } else {
            gtscribe_grammar::correct(&gtscribe_text::format(
                raw,
                gtscribe_text::Format::default(),
            ))
            .0
        };
        let text = if clean {
            gtscribe_grammar::clean(&text)
        } else {
            text
        };
        format!(
            "{{\"type\":\"{kind}\",\"raw_text\":{},\"text\":{}}}",
            json_str(raw),
            json_str(&text)
        )
    } else {
        format!("{{\"type\":\"{kind}\",\"text\":{}}}", json_str(raw))
    }
}

/// The settings of one session: the relay's own, with what the client asked
/// for in the query string (`/ws?punctuate=0&auto_stop=2`):
///
/// - `punctuate`, `grammar`, `clean`, `format` (capitals): `1` or `0`
/// - `auto_stop`: seconds of quiet after speech that end the session (0.2
///   to 30), or `0` for none
/// - `steady_level`: `1` or `0`
///
/// Unknown names are left alone (`locale` is read elsewhere).
fn session_config(config: &Config, query: &str) -> Result<Config, String> {
    let mut session = config.clone();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let switch = || match value {
            "1" | "true" | "on" => Ok(true),
            "0" | "false" | "off" => Ok(false),
            _ => Err(format!("{name} must be 1 or 0")),
        };
        match name {
            "punctuate" => session.punctuate = switch()?,
            "grammar" => session.grammar = switch()?,
            "clean" => session.clean = switch()?,
            "format" => session.format = switch()?,
            "steady_level" => session.upstream.steady_level = switch()?,
            "auto_stop" => {
                session.auto_stop_seconds = match value.parse::<f64>() {
                    Ok(0.0) => 0.0,
                    Ok(s) if (0.2..=30.0).contains(&s) => s,
                    _ => return Err("auto_stop must be 0, or seconds from 0.2 to 30".into()),
                }
            }
            _ => {}
        }
    }
    Ok(session)
}

/// Longest a pass may be valid for.
const PASS_LIFETIME: u64 = 24 * 3600;

/// A pass for one site's members: `<expiry>_<member>_<address>_<signature>`,
/// the expiry in Unix seconds (a day ahead at most), the member's user ID
/// at the site, the address the site gave it to (an IPv4 address, or an
/// IPv6 /64 network with `-` for `:`, as [`pass_address`] writes it), and
/// HMAC-SHA256 of `gtscribe-pass:<expiry>:<member>:<address>` (the address
/// with its colons) under the shared secret, in lower-case hex. The relay
/// takes it only from that address. Returns the member.
pub fn pass_member(secret: &[u8], pass: &str, now: u64, visitor: std::net::IpAddr) -> Option<u64> {
    let mut parts = pass.split('_');
    let (until, member, address, signature) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let until: u64 = until.parse().ok()?;
    let member: u64 = member.parse().ok()?;
    let address = address.replace('-', ":");
    if parts.next().is_some()
        || until <= now
        || until > now + PASS_LIFETIME
        || signature.len() != 64
    {
        return None;
    }
    if address != pass_address(visitor) {
        return None;
    }
    let signature: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(signature.get(2 * i..2 * i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret);
    ring::hmac::verify(
        &key,
        format!("gtscribe-pass:{until}:{member}:{address}").as_bytes(),
        &signature,
    )
    .ok()?;
    Some(member)
}

/// How a pass names the address it is for: an IPv4 address as written, an
/// IPv6 one by its /64 network (`2001:db8:1:2::`).
pub fn pass_address(address: std::net::IpAddr) -> String {
    use std::net::{IpAddr, Ipv6Addr};
    match address {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0).to_string()
            }
        },
        v4 => v4.to_string(),
    }
}

/// A pass for `secret`, `member` and `address` valid until `until` (for
/// tests and for sites that hand them out from Rust).
pub fn make_pass(secret: &[u8], until: u64, member: u64, address: std::net::IpAddr) -> String {
    let address = pass_address(address);
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret);
    let tag = ring::hmac::sign(
        &key,
        format!("gtscribe-pass:{until}:{member}:{address}").as_bytes(),
    );
    let hex: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("{until}_{member}_{}_{hex}", address.replace(':', "-"))
}

/// The member whose valid pass the query carries, if any.
fn pass_holder(config: &Config, query: &str, visitor: std::net::IpAddr) -> Option<u64> {
    let secret = config.pass_secret.as_ref()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let pass = query.split('&').find_map(|p| p.strip_prefix("pass="))?;
    pass_member(secret, pass, now, visitor)
        .or_else(|| first_pass_valid(secret, pass, now).then_some(0))
}

/// The first kind of pass, `<expiry>.<signature>` of `gtscribe-pass:<expiry>`,
/// bound to no member or address: taken (as member 0) until the sites that
/// hand them out give the kind above.
fn first_pass_valid(secret: &[u8], pass: &str, now: u64) -> bool {
    let Some((until, signature)) = pass.split_once('.') else {
        return false;
    };
    let Ok(until) = until.parse::<u64>() else {
        return false;
    };
    let Some(signature) = (0..32)
        .map(|i| u8::from_str_radix(signature.get(2 * i..2 * i + 2)?, 16).ok())
        .collect::<Option<Vec<u8>>>()
    else {
        return false;
    };
    until > now
        && until <= now + PASS_LIFETIME
        && ring::hmac::verify(
            &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret),
            format!("gtscribe-pass:{until}").as_bytes(),
            &signature,
        )
        .is_ok()
}

/// What a running session holds until it ends: its visitor's or its
/// member's place.
enum Held<'a> {
    Visitor(#[allow(dead_code)] VisitorSlot<'a>),
    Member(#[allow(dead_code)] MemberSlot<'a>),
}

/// Admit a session: a member with a valid pass by the member limits, anyone
/// else by the visitor limits. The place held, and how long the session
/// may run (`None`: no limit but the session's own).
fn admit_session<'a>(
    visitors: &'a Visitors,
    config: &Config,
    query: &str,
    visitor: std::net::IpAddr,
) -> Result<(Held<'a>, Option<Duration>), String> {
    match pass_holder(config, query, visitor) {
        Some(member) => visitors
            .admit_member(member, config)
            .map(|slot| (Held::Member(slot), None)),
        None => visitors
            .admit(visitor, config)
            .map(|(slot, left)| (Held::Visitor(slot), left)),
    }
}

/// A locale as the service takes it: `en`, `en_GB`, `zh_Hant_TW` (or with `-`).
fn valid_locale(l: &str) -> bool {
    let mut parts = l.split(['_', '-']);
    let language = parts.next().unwrap_or("");
    (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.clone().count() <= 2
        && parts.all(|p| (2..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// What each visitor is using: sessions running now, and the sessions of
/// the last hour (when each ended, and how long it ran).
#[derive(Default)]
struct Visitors(
    Mutex<std::collections::HashMap<std::net::IpAddr, Visitor>>,
    /// Sessions running now for each member with a pass.
    Mutex<std::collections::HashMap<u64, usize>>,
);

#[derive(Default)]
struct Visitor {
    active: usize,
    used: std::collections::VecDeque<(Instant, Duration)>,
}

const HOUR: Duration = Duration::from_secs(3600);

/// One visitor's session, counted while it lives.
struct VisitorSlot<'a> {
    visitors: &'a Visitors,
    address: std::net::IpAddr,
    began: Instant,
}

impl Drop for VisitorSlot<'_> {
    fn drop(&mut self) {
        let mut all = self.visitors.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(v) = all.get_mut(&self.address) {
            v.active = v.active.saturating_sub(1);
            v.used.push_back((Instant::now(), self.began.elapsed()));
        }
    }
}

/// One member's session, counted while it lives.
struct MemberSlot<'a> {
    visitors: &'a Visitors,
    member: u64,
}

impl Drop for MemberSlot<'_> {
    fn drop(&mut self) {
        let mut all = self.visitors.1.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = all.get_mut(&self.member) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                all.remove(&self.member);
            }
        }
    }
}

impl Visitors {
    /// Admit a session for a member with a valid pass: no visitor limits,
    /// only the member's own, which the log records by user ID.
    fn admit_member(&self, member: u64, config: &Config) -> Result<MemberSlot<'_>, String> {
        if config.blocked_members.contains(&member) {
            eprintln!("member {member}: refused (blocked)");
            return Err("dictation is turned off for this account".into());
        }
        let mut all = self.1.lock().unwrap_or_else(|p| p.into_inner());
        let n = all.entry(member).or_default();
        if config.max_sessions_per_member > 0 && *n >= config.max_sessions_per_member {
            eprintln!("member {member}: refused ({n} sessions running)");
            return Err(format!(
                "too many sessions for this account at once (at most {})",
                config.max_sessions_per_member
            ));
        }
        *n += 1;
        eprintln!("member {member}: session ({n} running)");
        Ok(MemberSlot {
            visitors: self,
            member,
        })
    }

    /// Admit a session from `address`: the slot, and how long the session
    /// may run (`None`: no visitor limit); or why not.
    fn admit(
        &self,
        address: std::net::IpAddr,
        config: &Config,
    ) -> Result<(VisitorSlot<'_>, Option<Duration>), String> {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if all.len() > 4096 {
            all.retain(|_, v| {
                v.used.retain(|(end, _)| now.duration_since(*end) < HOUR);
                v.active > 0 || !v.used.is_empty()
            });
        }
        let v = all.entry(address).or_default();
        v.used.retain(|(end, _)| now.duration_since(*end) < HOUR);
        if config.max_sessions_per_visitor > 0 && v.active >= config.max_sessions_per_visitor {
            return Err(format!(
                "too many sessions from your address at once (at most {})",
                config.max_sessions_per_visitor
            ));
        }
        let budget = Duration::from_secs(config.seconds_per_visitor_per_hour);
        let left = if budget.is_zero() {
            None
        } else {
            let spent: Duration = v.used.iter().map(|(_, d)| *d).sum();
            if spent + Duration::from_secs(1) > budget {
                // Free again once enough of the oldest sessions are an hour old.
                let mut freed = Duration::ZERO;
                let mut wait = HOUR;
                for (end, d) in &v.used {
                    freed += *d;
                    if spent.saturating_sub(freed) + Duration::from_secs(1) <= budget {
                        wait = HOUR.saturating_sub(now.duration_since(*end));
                        break;
                    }
                }
                return Err(format!(
                    "dictation limit reached ({} minutes an hour); try again in {} minutes",
                    config.seconds_per_visitor_per_hour.div_ceil(60),
                    wait.as_secs().div_ceil(60).max(1)
                ));
            }
            Some(budget - spent)
        };
        v.active += 1;
        Ok((
            VisitorSlot {
                visitors: self,
                address,
                began: now,
            },
            left,
        ))
    }
}

/// The visitor a connection counts for: its address, or with
/// `behind_proxy` and a connection from this machine, the last address in
/// `X-Forwarded-For`; IPv6 addresses by their /64.
fn visitor_address(
    peer: Option<std::net::IpAddr>,
    forwarded: Option<&str>,
    behind_proxy: bool,
) -> std::net::IpAddr {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let mut address = peer.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    // The proxy is on this machine: the loopback address, or a private one
    // (a proxy in a container reaches the relay over a Docker bridge).
    let nearby = match address {
        IpAddr::V4(a) => a.is_loopback() || a.is_private(),
        IpAddr::V6(a) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00,
    };
    if behind_proxy && nearby {
        if let Some(a) = forwarded
            .and_then(|f| f.rsplit(',').next())
            .and_then(|a| a.trim().parse::<IpAddr>().ok())
        {
            address = a;
        }
    }
    match address {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        },
        v4 => v4,
    }
}

struct Slot<'a>(&'a AtomicUsize);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn handle(mut stream: TcpStream, config: &Config, active: &AtomicUsize, visitors: &Visitors) {
    let peer = stream.peer_addr().ok().map(|a| a.ip());
    let _ = stream.set_read_timeout(Some(Duration::from_secs(config.idle_seconds.max(1))));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_nodelay(true);
    let Ok(clone) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(clone);
    let mut request = String::new();
    let (mut key, mut origin, mut upgrade) = (None, None, false);
    let mut forwarded: Option<String> = None;
    let mut content_length: Option<u64> = None;
    let mut lines = 0;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(n) if n > 0 && line.len() < 8192 && lines < 100 => {}
            _ => return,
        }
        lines += 1;
        if line == "\r\n" || line == "\n" {
            break;
        }
        if request.is_empty() {
            request = line.clone();
        } else if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "sec-websocket-key" => key = Some(value.to_owned()),
                "origin" => origin = Some(value.to_owned()),
                "upgrade" => upgrade = value.eq_ignore_ascii_case("websocket"),
                "content-length" => content_length = value.parse().ok(),
                "x-forwarded-for" => forwarded = Some(value.to_owned()),
                _ => {}
            }
        }
    }
    let mut parts = request.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let visitor = visitor_address(peer, forwarded.as_deref(), config.behind_proxy);
    let session_settings = match session_config(config, query) {
        Ok(c) => c,
        Err(message) if method == "POST" => {
            return respond(
                &mut stream,
                "400 Bad Request",
                "application/json; charset=utf-8",
                &(error_record(&message, None) + "\n"),
            )
        }
        Err(message) => {
            return respond(
                &mut stream,
                "400 Bad Request",
                "text/plain",
                &(message + "\n"),
            )
        }
    };
    let config = &session_settings;
    if method == "OPTIONS" && path == "/transcribe" {
        // A browser asking whether its page may post a recording here.
        let allowed = config.allowed_origins.is_empty()
            || origin
                .as_ref()
                .is_some_and(|o| config.allowed_origins.contains(o));
        let _ = match (allowed, &origin) {
            (true, Some(o)) => write!(
                stream,
                "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: {o}\r\nAccess-Control-Allow-Methods: POST\r\nAccess-Control-Allow-Headers: Content-Type\r\nAccess-Control-Max-Age: 600\r\nVary: Origin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            _ => write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
        };
        return;
    }
    if method == "POST" && path == "/transcribe" {
        return transcribe_post(
            stream,
            reader,
            config,
            (active, visitors, visitor),
            query,
            origin,
            content_length,
        );
    }
    if method != "GET" {
        return respond(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            "GET only (POST for /transcribe)\n",
        );
    }
    match path {
        "/" => return respond(&mut stream, "200 OK", "text/html; charset=utf-8", PAGE),
        "/gtscribe.js" => {
            return respond(
                &mut stream,
                "200 OK",
                "text/javascript; charset=utf-8",
                CLIENT_JS,
            )
        }
        "/health" => return respond(&mut stream, "200 OK", "text/plain", "ok\n"),
        "/ws" => {}
        _ => return respond(&mut stream, "404 Not Found", "text/plain", "not found\n"),
    }
    let Some(key) = key.filter(|_| upgrade) else {
        return respond(
            &mut stream,
            "400 Bad Request",
            "text/plain",
            "WebSocket upgrade required\n",
        );
    };
    // `/ws?locale=es_ES`: the recognition language for this session.
    let locale = match query.split('&').find_map(|p| p.strip_prefix("locale=")) {
        None | Some("") => None,
        Some(l) if valid_locale(l) => Some(l.replace('-', "_")),
        Some(_) => {
            return respond(
                &mut stream,
                "400 Bad Request",
                "text/plain",
                "locale must look like en_GB\n",
            )
        }
    };
    if !config.allowed_origins.is_empty()
        && !origin.is_some_and(|o| config.allowed_origins.contains(&o))
    {
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            "origin not allowed\n",
        );
    }
    if active.fetch_add(1, Ordering::SeqCst) >= config.max_sessions {
        active.fetch_sub(1, Ordering::SeqCst);
        return respond(
            &mut stream,
            "503 Service Unavailable",
            "text/plain",
            "too many sessions\n",
        );
    }
    let _slot = Slot(active);
    // A visitor over its limits gets a session that only says so, which a
    // page shows (a refused upgrade only tells it the relay is unreachable).
    // A member's pass skips the visitor limits.
    let admitted = admit_session(visitors, config, query, visitor);
    if write!(
        stream,
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        ws::accept_key(&key)
    )
    .is_err()
    {
        return;
    }

    let (_visitor_slot, left) = match admitted {
        Ok(admitted) => admitted,
        Err(message) => {
            let _ = ws::write_text(&mut stream, &error_record(&message, None), false);
            let _ = ws::write_frame(&mut stream, 0x8, &[], false);
            return;
        }
    };
    let writer = Arc::new(Mutex::new(stream));
    let send = {
        let writer = writer.clone();
        move |text: String| {
            let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
            let _ = ws::write_text(&mut *w, &text, false);
        }
    };
    let mut upstream = config.upstream.clone();
    upstream.cancel = gtscribe_core::CancelToken::new();
    let limit = Duration::from_secs(config.max_seconds.max(1)).min(left.unwrap_or(Duration::MAX));
    upstream.timeout = Some(upstream.timeout.map_or(limit, |t| t.min(limit)));
    if let Some(l) = &locale {
        upstream.profile.locale = l.clone();
        upstream
            .fallback_profiles
            .iter_mut()
            .for_each(|p| p.locale = l.clone());
    }
    // Punctuation and grammar are English only: any other language gets
    // capitals (sentence starts) instead.
    let capitals = gtscribe_text::Capitals::of_locale(&upstream.profile.locale);
    let english = capitals == gtscribe_text::Capitals::English;
    // Another language is punctuated if a model for it was given.
    let language = (!english)
        .then(|| {
            let spoken = upstream.profile.locale.to_ascii_lowercase();
            let spoken = spoken.split(['_', '-']).next().unwrap_or("");
            config.languages.get(spoken).cloned()
        })
        .flatten();
    let (punctuate, grammar) = (
        config.punctuate && (english || language.is_some()),
        config.grammar && english,
    );
    let clean = config.clean && english;
    let format = config.format || ((config.punctuate || config.grammar) && !punctuate);
    let punctuator = || match &language {
        Some(language) => gtscribe_auto::LivePunctuator::new().in_language(language.clone()),
        None => gtscribe_auto::LivePunctuator::new(),
    };
    // The last partial as shown to the client, for the error record.
    let shown = Arc::new(Mutex::new(None::<String>));
    let live = Arc::new(Mutex::new(punctuator()));
    // How many words at the start of each partial the service marks as
    // settled; the rest may still change. Formatting keeps the words, so
    // the count holds for `text` as well as `raw_text`.
    let settled = Arc::new(AtomicUsize::new(0));
    upstream.settled_words = Some(settled.clone());
    // Where each partial reaches in the audio: pauses are matched to words
    // by that, so it works however fast the audio arrives.
    let reach = Arc::new(std::sync::atomic::AtomicU64::new(0));
    upstream.audio_micros = Some(reach.clone());
    // Whether the text at rest (the speaker quiet after the newest words)
    // went out since the last partial result.
    let rested = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let on_partial = {
        let (send, shown, live) = (send.clone(), shown.clone(), live.clone());
        let rested = rested.clone();
        move |raw: &str| {
            rested.store(false, Ordering::SeqCst);
            let settled = settled.load(Ordering::SeqCst);
            // How far into the audio this result reaches, when the service
            // says: a client that loses its connection to the relay can go
            // on in a new session from there.
            let at = reach.load(Ordering::SeqCst);
            let position = match at {
                0 => String::new(),
                at => format!(",\"audio_seconds\":{:.2}", at as f64 / 1e6),
            };
            let text = if punctuate {
                live.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .partial_at(raw, at as f64 / 1e6)
            } else {
                partial_text(raw, format, grammar, capitals)
            };
            let record = if format || punctuate || grammar {
                format!("{{\"type\":\"partial\",\"raw_text\":{},\"text\":{},\"settled_words\":{settled}{position}}}", json_str(raw), json_str(&text))
            } else {
                format!(
                    "{{\"type\":\"partial\",\"text\":{},\"settled_words\":{settled}{position}}}",
                    json_str(raw)
                )
            };
            *shown.lock().unwrap_or_else(|p| p.into_inner()) = Some(text);
            send(record)
        }
    };
    let mut session = match StreamingSession::start(upstream, on_partial) {
        Ok(s) => s,
        Err(e) => return send(error_record(&e.to_string(), None)),
    };
    if config.auto_stop_seconds >= 0.2 {
        session.detect_end_of_speech(Duration::from_secs_f64(config.auto_stop_seconds));
    }
    // Frames are read from the buffered reader (it may already hold bytes
    // that followed the handshake); pongs go out through the shared writer.
    struct Duplex<'a>(&'a mut BufReader<TcpStream>, &'a Mutex<TcpStream>);
    impl Read for Duplex<'_> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Duplex<'_> {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1.lock().unwrap_or_else(|p| p.into_inner()).write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    // Pauses in the speech tell the punctuator where sentences and clauses
    // end; each is matched to the words by its place in the audio.
    let mut detector = gtscribe_core::PauseDetector::new();
    let outcome = loop {
        match ws::read_message(&mut Duplex(&mut reader, &writer), true) {
            Ok(ws::Message::Binary(pcm)) => {
                if let Err(e) = session.write(&pcm) {
                    break Err(e.to_string());
                }
                if punctuate {
                    let pauses = detector.push(&pcm);
                    let cues = detector.take_cues();
                    let mut live = live.lock().unwrap_or_else(|p| p.into_inner());
                    for pause in pauses {
                        live.pause_at(
                            pause.length.as_secs_f32(),
                            (pause.start + pause.length).as_secs_f64(),
                        );
                    }
                    for c in cues {
                        live.cue_at(c.end.as_secs_f64(), c.value);
                    }
                    // The speaker stopped: end the last sentence on screen
                    // now, a question mark included, not when the final
                    // result comes.
                    if detector.quiet_for().is_some_and(|q| q >= AT_REST)
                        && !rested.swap(true, Ordering::SeqCst)
                    {
                        if let Some(text) = live.at_rest() {
                            let words = text.split_whitespace().count();
                            let record = format!(
                                "{{\"type\":\"partial\",\"raw_text\":{},\"text\":{},\"settled_words\":{words}}}",
                                json_str(live.last_raw()),
                                json_str(&text)
                            );
                            *shown.lock().unwrap_or_else(|p| p.into_inner()) = Some(text);
                            send(record);
                        }
                    }
                }
                // The speaker stopped: deliver the final result unasked.
                if session.speech_ended() {
                    break session.finish().map_err(|e| e.to_string());
                }
            }
            Ok(ws::Message::Text(t)) if t.trim() == "finish" => {
                break session.finish().map_err(|e| e.to_string());
            }
            // "cancel", a close frame, a dropped socket or an idle timeout.
            _ => {
                session.cancel();
                return;
            }
        }
    };
    // The final record also carries the service's confidence, when it gave one.
    let with_confidence = |mut record: String, t: &gtscribe_core::Transcript| {
        if let Some(c) = t.confidence() {
            record.pop();
            record.push_str(&format!(",\"confidence\":{c:.3}}}"));
        }
        record
    };
    match outcome {
        Ok(t) if punctuate => {
            let text = live
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .finish(&t.text);
            let text = if grammar {
                gtscribe_grammar::correct(&text).0
            } else {
                text
            };
            let text = if clean {
                gtscribe_grammar::clean(&text)
            } else {
                text
            };
            let record = format!(
                "{{\"type\":\"final\",\"raw_text\":{},\"text\":{}}}",
                json_str(&t.text),
                json_str(&text)
            );
            send(with_confidence(record, &t))
        }
        Ok(t) => send(with_confidence(
            record(
                "final", &t.text, format, punctuate, grammar, clean, capitals,
            ),
            &t,
        )),
        Err(message) => {
            let partial = shown.lock().unwrap_or_else(|p| p.into_inner()).take();
            send(error_record(&message, partial.as_deref()))
        }
    }
    let mut w = writer.lock().unwrap_or_else(|p| p.into_inner());
    let _ = ws::write_frame(&mut *w, 0x8, &[], false);
}

/// Audio on its way to the service; its pauses go to the punctuator.
struct Paused<R> {
    inner: R,
    detector: gtscribe_core::PauseDetector,
    live: Option<Arc<Mutex<gtscribe_auto::LivePunctuator>>>,
}

impl<R: Read> Read for Paused<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some(live) = &self.live {
            let pauses = self.detector.push(&buf[..n]);
            let cues = self.detector.take_cues();
            let mut live = live.lock().unwrap_or_else(|p| p.into_inner());
            for pause in pauses {
                live.pause_at(
                    pause.length.as_secs_f32(),
                    (pause.start + pause.length).as_secs_f64(),
                );
            }
            for c in cues {
                live.cue_at(c.end.as_secs_f64(), c.value);
            }
        }
        Ok(n)
    }
}

/// Notes how much came through, and whether the source ended before the
/// announced length (a file may also simply not be read to its end: a WAV
/// with other chunks after its audio).
struct Counted<R> {
    inner: R,
    announced: u64,
    received: Arc<std::sync::atomic::AtomicU64>,
    cut_short: Arc<std::sync::atomic::AtomicBool>,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let so_far = self.received.fetch_add(n as u64, Ordering::SeqCst) + n as u64;
        if n == 0 && !buf.is_empty() && so_far < self.announced {
            self.cut_short.store(true, Ordering::SeqCst);
        }
        Ok(n)
    }
}

/// `POST /transcribe[?locale=es_ES]`: the body is one recording, a WAV file
/// of any usual kind or raw 16 kHz mono 16-bit PCM; the answer is the final
/// record as JSON (as on the WebSocket, without partial results). For
/// callers that have a file and no need for live text: other servers,
/// scripts, `curl --data-binary @clip.wav`.
fn transcribe_post(
    mut stream: TcpStream,
    reader: BufReader<TcpStream>,
    config: &Config,
    (active, visitors, visitor): (&AtomicUsize, &Visitors, std::net::IpAddr),
    query: &str,
    origin: Option<String>,
    content_length: Option<u64>,
) {
    // A page on an allowed origin may read the answer.
    let allowed = config.allowed_origins.is_empty()
        || origin
            .as_ref()
            .is_some_and(|o| config.allowed_origins.contains(o));
    let cors = match &origin {
        // Only what was checked against the list, or a plain origin, goes
        // into a header.
        Some(o) if allowed && o.bytes().all(|b| b.is_ascii_graphic()) => format!(
            "application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: {o}\r\nVary: Origin"
        ),
        _ => "application/json; charset=utf-8".to_owned(),
    };
    let json = cors.as_str();
    let fail = |stream: &mut TcpStream, status: &str, message: &str| {
        respond(stream, status, json, &(error_record(message, None) + "\n"))
    };
    let locale = match query.split('&').find_map(|p| p.strip_prefix("locale=")) {
        None | Some("") => None,
        Some(l) if valid_locale(l) => Some(l.replace('-', "_")),
        Some(_) => {
            return fail(
                &mut stream,
                "400 Bad Request",
                "locale must look like en_GB",
            )
        }
    };
    if !config.allowed_origins.is_empty()
        && !origin.is_some_and(|o| config.allowed_origins.contains(&o))
    {
        return fail(&mut stream, "403 Forbidden", "origin not allowed");
    }
    let Some(length) = content_length else {
        return fail(
            &mut stream,
            "411 Length Required",
            "send the recording with a Content-Length",
        );
    };
    if length > config.max_upload_bytes {
        return fail(
            &mut stream,
            "413 Payload Too Large",
            &format!("recording larger than {} bytes", config.max_upload_bytes),
        );
    }
    if active.fetch_add(1, Ordering::SeqCst) >= config.max_sessions {
        active.fetch_sub(1, Ordering::SeqCst);
        return fail(&mut stream, "503 Service Unavailable", "too many sessions");
    }
    let _slot = Slot(active);
    let admitted = admit_session(visitors, config, query, visitor);
    let (_visitor_slot, left) = match admitted {
        Ok(admitted) => admitted,
        Err(message) => return fail(&mut stream, "429 Too Many Requests", &message),
    };
    let mut upstream = config.upstream.clone();
    upstream.cancel = gtscribe_core::CancelToken::new();
    let limit = Duration::from_secs(config.max_seconds.max(1)).min(left.unwrap_or(Duration::MAX));
    upstream.timeout = Some(upstream.timeout.map_or(limit, |t| t.min(limit)));
    if let Some(l) = &locale {
        upstream.profile.locale = l.clone();
        upstream
            .fallback_profiles
            .iter_mut()
            .for_each(|p| p.locale = l.clone());
    }
    let capitals = gtscribe_text::Capitals::of_locale(&upstream.profile.locale);
    let english = capitals == gtscribe_text::Capitals::English;
    // Another language is punctuated if a model for it was given.
    let language = (!english)
        .then(|| {
            let spoken = upstream.profile.locale.to_ascii_lowercase();
            let spoken = spoken.split(['_', '-']).next().unwrap_or("");
            config.languages.get(spoken).cloned()
        })
        .flatten();
    let (punctuate, grammar) = (
        config.punctuate && (english || language.is_some()),
        config.grammar && english,
    );
    let clean = config.clean && english;
    let format = config.format || ((config.punctuate || config.grammar) && !punctuate);
    let punctuator = || match &language {
        Some(language) => gtscribe_auto::LivePunctuator::new().in_language(language.clone()),
        None => gtscribe_auto::LivePunctuator::new(),
    };
    // The recording is read from the socket as it is sent on.
    let received = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let cut_short = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let counted = Counted {
        inner: reader.take(length),
        announced: length,
        received: received.clone(),
        cut_short: cut_short.clone(),
    };
    // Pauses in the recording, matched to the words by their place in
    // the audio, as for a live session.
    let live = Arc::new(Mutex::new(punctuator()));
    let reach = Arc::new(std::sync::atomic::AtomicU64::new(0));
    upstream.audio_micros = Some(reach.clone());
    let audio = Paused {
        inner: gtscribe_core::Audio::new(counted),
        detector: gtscribe_core::PauseDetector::new(),
        live: punctuate.then(|| live.clone()),
    };
    let on_partial = {
        let live = live.clone();
        move |raw: &str| {
            if punctuate {
                live.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .partial_at(raw, reach.load(Ordering::SeqCst) as f64 / 1e6);
            }
        }
    };
    match gtscribe_core::recognize(audio, false, &upstream, on_partial) {
        // The caller hung up before the recording was complete: half a
        // recording is not answered as if it were the whole.
        Ok(_) if cut_short.load(Ordering::SeqCst) => {
            let got = received.load(Ordering::SeqCst);
            fail(
                &mut stream,
                "400 Bad Request",
                &format!("recording ended after {got} of {length} bytes"),
            )
        }
        Ok(t) => {
            let mut body = if punctuate {
                let text = live
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .finish(&t.text);
                let text = if grammar {
                    gtscribe_grammar::correct(&text).0
                } else {
                    text
                };
                let text = if clean {
                    gtscribe_grammar::clean(&text)
                } else {
                    text
                };
                format!(
                    "{{\"type\":\"final\",\"raw_text\":{},\"text\":{}}}",
                    json_str(&t.text),
                    json_str(&text)
                )
            } else {
                record(
                    "final", &t.text, format, punctuate, grammar, clean, capitals,
                )
            };
            if let Some(c) = t.confidence() {
                body.pop();
                body.push_str(&format!(",\"confidence\":{c:.3}}}"));
            }
            respond(&mut stream, "200 OK", json, &(body + "\n"))
        }
        // A file that is not audio this can read is the caller's mistake;
        // anything else went wrong further on.
        Err(gtscribe_core::Error::Io(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
            fail(&mut stream, "400 Bad Request", &e.to_string())
        }
        Err(gtscribe_core::Error::Protocol(m)) if m.contains("half a 16-bit sample") => {
            fail(&mut stream, "400 Bad Request", &m)
        }
        Err(e) => fail(&mut stream, "502 Bad Gateway", &e.to_string()),
    }
}

/// Quiet after speech that ends the last sentence on screen.
const AT_REST: Duration = Duration::from_millis(800);

/// Serve connections from `listener` until the process exits.
pub fn serve(listener: TcpListener, config: Config) {
    let config = Arc::new(config);
    let active = Arc::new(AtomicUsize::new(0));
    let visitors = Arc::new(Visitors::default());
    for stream in listener.incoming().flatten() {
        let (config, active, visitors) = (config.clone(), active.clone(), visitors.clone());
        let _ = std::thread::Builder::new()
            .name("gtscribe-client".into())
            .spawn(move || handle(stream, &config, &active, &visitors));
    }
}

#[cfg(test)]
mod tests {
    use super::{partial_text, record, visitor_address};

    #[test]
    fn visitors_are_addresses_and_ipv6_networks() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        // An IPv6 visitor is its /64: one household or phone has many.
        assert_eq!(
            visitor_address(Some(ip("2001:db8:1:2:aaaa::1")), None, false),
            ip("2001:db8:1:2::")
        );
        assert_eq!(
            visitor_address(Some(ip("::ffff:192.0.2.7")), None, false),
            ip("192.0.2.7")
        );
        // Forwarded addresses count only from this machine, behind a proxy.
        let fwd = Some("203.0.113.9, 192.0.2.7");
        assert_eq!(
            visitor_address(Some(ip("127.0.0.1")), fwd, true),
            ip("192.0.2.7")
        );
        assert_eq!(
            visitor_address(Some(ip("192.0.2.200")), fwd, true),
            ip("192.0.2.200")
        );
        assert_eq!(
            visitor_address(Some(ip("127.0.0.1")), fwd, false),
            ip("127.0.0.1")
        );
        assert_eq!(
            visitor_address(Some(ip("::1")), Some("junk"), true),
            ip("::")
        );
    }

    const RAW: &str = "they was late and i have went home";

    #[test]
    fn plain_records_carry_only_the_text() {
        assert_eq!(
            record(
                "final",
                RAW,
                false,
                false,
                false,
                false,
                gtscribe_text::Capitals::English
            ),
            format!("{{\"type\":\"final\",\"text\":\"{RAW}\"}}")
        );
    }

    #[test]
    fn partials_without_punctuate_are_only_capitalized() {
        assert_eq!(
            partial_text(RAW, true, true, gtscribe_text::Capitals::English),
            "They was late and I have went home"
        );
        assert_eq!(
            partial_text(RAW, false, false, gtscribe_text::Capitals::English),
            RAW
        );
    }

    #[test]
    fn clean_leaves_out_unmeant_words_in_the_final_result_only() {
        let raw = "so you know we we sold it";
        let english = gtscribe_text::Capitals::English;
        let cleaned = record("final", raw, false, true, false, true, english);
        assert!(
            cleaned.contains("\"text\":\"So, we sold it.\""),
            "{cleaned}"
        );
        assert!(
            cleaned.contains(&format!("\"raw_text\":\"{raw}\"")),
            "{cleaned}"
        );
        let only = record("final", raw, false, false, false, true, english);
        assert!(only.contains("\"text\":\"so we sold it\""), "{only}");
        let partial = record("partial", raw, false, false, false, true, english);
        assert_eq!(
            partial,
            format!("{{\"type\":\"partial\",\"text\":\"{raw}\"}}")
        );
        let other = record(
            "final",
            raw,
            false,
            false,
            false,
            true,
            gtscribe_text::Capitals::Plain,
        );
        assert_eq!(other, format!("{{\"type\":\"final\",\"text\":\"{raw}\"}}"));
    }

    #[test]
    fn final_text_follows_the_options() {
        let punctuated = record(
            "final",
            RAW,
            false,
            true,
            false,
            false,
            gtscribe_text::Capitals::English,
        );
        assert!(
            punctuated.contains("\"text\":\"They was late and I have went home.\""),
            "{punctuated}"
        );
        let corrected = record(
            "final",
            RAW,
            false,
            true,
            true,
            false,
            gtscribe_text::Capitals::English,
        );
        assert!(
            corrected.contains("\"text\":\"They were late and I have gone home.\""),
            "{corrected}"
        );
        let grammar_only = record(
            "final",
            RAW,
            false,
            false,
            true,
            false,
            gtscribe_text::Capitals::English,
        );
        assert!(
            grammar_only.contains("\"text\":\"They were late and I have gone home\""),
            "{grammar_only}"
        );
        assert!(
            corrected.contains(&format!("\"raw_text\":\"{RAW}\"")),
            "{corrected}"
        );
    }
}
