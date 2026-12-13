//! HTTPS on every address but loopback, and the certificate recweb makes for
//! itself: `/var/lib/recweb/server.{crt,key}`, made again when it has expired.

use anyhow::{Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, StreamOwned};
use std::fs;
use std::io;
use std::net::{IpAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where the service keeps its certificate and key (`StateDirectory=recweb`).
pub const STATE_DIR: &str = "/var/lib/recweb";

/// Made again when the certificate has less than this left.
const RENEW_BEFORE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn cert_path(dir: &Path) -> PathBuf {
    dir.join("server.crt")
}

fn key_path(dir: &Path) -> PathBuf {
    dir.join("server.key")
}

/// The TLS configuration for the listener: the certificate that is there, or a
/// new one for this host's name and addresses.
pub fn server_config(dir: &Path) -> Result<Arc<ServerConfig>> {
    let cert = cert_path(dir);
    let key = key_path(dir);
    let (certs, key_der) = match load(&cert, &key) {
        Ok(pair) => pair,
        Err(why) => {
            eprintln!("recweb: {why}; making a certificate for this host");
            make(dir)?
        }
    };
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key_der)
        .context("the certificate and its key do not go together")?;
    Ok(Arc::new(config))
}

fn load(cert: &Path, key: &Path) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let cert_pem = fs::read_to_string(cert)
        .with_context(|| format!("there is no certificate at {}", cert.display()))?;
    let key_pem = fs::read_to_string(key)
        .with_context(|| format!("there is no key at {}", key.display()))?;
    let certs = certificates(&cert_pem)?;
    let first = certs
        .first()
        .context("the certificate file holds no certificate")?;
    if let Some(not_after) = not_after(first.as_ref()) {
        let now = SystemTime::now();
        if not_after <= now + RENEW_BEFORE {
            anyhow::bail!("the certificate at {} has expired or is about to", cert.display());
        }
    }
    let key_der = private_key(&key_pem)?;
    Ok((certs, key_der))
}

fn make(dir: &Path) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let names = names()?;
    let mut params = rcgen::CertificateParams::new(names.clone())?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, names.first().cloned().unwrap_or_default());
    let (year, month, day) = today();
    params.not_before = rcgen::date_time_ymd(year, month, day);
    params.not_after = rcgen::date_time_ymd(year + 2, month, day);
    let signing = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let certificate = params.self_signed(&signing)?;

    write_private(&key_path(dir), signing.serialize_pem().as_bytes())?;
    write(&cert_path(dir), certificate.pem().as_bytes())?;
    let certs = certificates(&certificate.pem())?;
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(signing.serialize_der()));
    Ok((certs, key_der))
}

fn unix_time(time: SystemTime) -> (i32, u8, u8) {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    civil_from_days((seconds / 86_400) as i64)
}

/// Today, in UTC, as a year, month and day.
fn today() -> (i32, u8, u8) {
    let (year, month, day) = unix_time(SystemTime::now());
    // The 29th of February is not in every year; rcgen refuses a date that is
    // not, so the certificate is dated from the day before.
    let day = if month == 2 && day == 29 { 28 } else { day };
    (year, month, day)
}

/// The civil date for a count of days since 1970-01-01.
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era as i32 + era as i32 * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u8;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u8;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes).with_context(|| format!("writing {}", temporary.display()))?;
    fs::set_permissions(&temporary, std::os::unix::fs::PermissionsExt::from_mode(0o644))?;
    fs::rename(&temporary, path).with_context(|| format!("naming {}", path.display()))?;
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes).with_context(|| format!("writing {}", temporary.display()))?;
    fs::set_permissions(&temporary, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    fs::rename(&temporary, path).with_context(|| format!("naming {}", path.display()))?;
    Ok(())
}

fn certificates(pem: &str) -> Result<Vec<CertificateDer<'static>>> {
    let mut certs = Vec::new();
    for block in pem_blocks(pem, "CERTIFICATE") {
        certs.push(CertificateDer::from(block));
    }
    Ok(certs)
}

fn private_key(pem: &str) -> Result<PrivateKeyDer<'static>> {
    if let Some(block) = pem_blocks(pem, "PRIVATE KEY").into_iter().next() {
        return Ok(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(block)));
    }
    if let Some(block) = pem_blocks(pem, "EC PRIVATE KEY").into_iter().next() {
        return Ok(PrivateKeyDer::Sec1(rustls::pki_types::PrivateSec1KeyDer::from(
            block,
        )));
    }
    anyhow::bail!("the key file holds no private key this program can read")
}

/// The DER inside every `-----BEGIN …-----` block of that label.
fn pem_blocks(pem: &str, label: &str) -> Vec<Vec<u8>> {
    use base64::Engine;
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let mut blocks = Vec::new();
    let mut rest = pem;
    while let Some(start) = rest.find(&begin) {
        let after = &rest[start + begin.len()..];
        let Some(stop) = after.find(&end) else {
            break;
        };
        let body: String = after[..stop]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(body) {
            blocks.push(bytes);
        }
        rest = &after[stop + end.len()..];
    }
    blocks
}

/// The host's name, then every address it has, for the certificate.
fn names() -> Result<Vec<String>> {
    let mut names = Vec::new();
    let host = hostname();
    if !host.is_empty() {
        names.push(host);
    }
    for address in addresses()? {
        let text = address.to_string();
        if !names.contains(&text) {
            names.push(text);
        }
    }
    if names.is_empty() {
        names.push("localhost".to_string());
    }
    Ok(names)
}

pub fn hostname() -> String {
    if let Ok(name) = fs::read_to_string("/proc/sys/kernel/hostname") {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    unsafe {
        let mut buffer = [0u8; 256];
        if libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) == 0 {
            let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
            return String::from_utf8_lossy(&buffer[..end]).into_owned();
        }
    }
    String::new()
}

/// Every address of this host, from the kernel.
fn addresses() -> Result<Vec<IpAddr>> {
    let mut found = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Err(io::Error::last_os_error()).context("reading this host's addresses");
    }
    struct Guard(*mut libc::ifaddrs);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe { libc::freeifaddrs(self.0) };
        }
    }
    let _guard = Guard(list);
    let mut current = list;
    while !current.is_null() {
        let interface = unsafe { &*current };
        if !interface.ifa_addr.is_null() {
            let family = unsafe { (*interface.ifa_addr).sa_family as i32 };
            match family {
                libc::AF_INET => {
                    let address = unsafe { &*(interface.ifa_addr as *const libc::sockaddr_in) };
                    let bytes = address.sin_addr.s_addr.to_ne_bytes();
                    found.push(IpAddr::from(bytes));
                }
                libc::AF_INET6 => {
                    let address = unsafe { &*(interface.ifa_addr as *const libc::sockaddr_in6) };
                    found.push(IpAddr::from(address.sin6_addr.s6_addr));
                }
                _ => {}
            }
        }
        current = unsafe { (*current).ifa_next };
    }
    Ok(found)
}

// ------------------------------------------------------- when the certificate ends

/// The not-after time of a DER certificate, for deciding whether to make a new
/// one. None when the bytes cannot be read; then they are used as they are.
fn not_after(der: &[u8]) -> Option<SystemTime> {
    let (tag, certificate, _) = tlv(der)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, tbs, _) = tlv(certificate)?;
    if tag != 0x30 {
        return None;
    }
    let mut rest = tbs;
    while let Some((tag, content, used)) = tlv(rest) {
        if tag == 0x30 {
            // Validity is the first SEQUENCE whose two children are times.
            let first = tlv(content);
            let second = first.and_then(|(_, _, used)| tlv(&content[used..]));
            if let (Some((a, _, _)), Some((b, after, _))) = (first, second) {
                if (a == 0x17 || a == 0x18) && (b == 0x17 || b == 0x18) {
                    return parse_time(b, after);
                }
            }
        }
        rest = &rest[used..];
    }
    None
}

/// One DER element: its tag, its content and how many bytes it took.
fn tlv(bytes: &[u8]) -> Option<(u8, &[u8], usize)> {
    let tag = *bytes.first()?;
    let first = *bytes.get(1)? as usize;
    let (length, head) = if first < 0x80 {
        (first, 2)
    } else {
        let count = first & 0x7f;
        if count == 0 || count > 4 || bytes.len() < 2 + count {
            return None;
        }
        let mut length = 0usize;
        for byte in &bytes[2..2 + count] {
            length = (length << 8) | *byte as usize;
        }
        (length, 2 + count)
    };
    let end = head.checked_add(length)?;
    if end > bytes.len() {
        return None;
    }
    Some((tag, &bytes[head..end], end))
}

fn parse_time(tag: u8, bytes: &[u8]) -> Option<SystemTime> {
    let text = std::str::from_utf8(bytes).ok()?;
    let digits = text.trim_end_matches('Z');
    let (year, rest) = if tag == 0x17 {
        let short: i32 = digits.get(0..2)?.parse().ok()?;
        let year = if short < 50 { 2000 + short } else { 1900 + short };
        (year, &digits[2..])
    } else {
        let year: i32 = digits.get(0..4)?.parse().ok()?;
        (year, &digits[4..])
    };
    let month: u32 = rest.get(0..2)?.parse().ok()?;
    let day: u32 = rest.get(2..4)?.parse().ok()?;
    let hour: i64 = rest.get(4..6)?.parse().ok()?;
    let minute: i64 = rest.get(6..8)?.parse().ok()?;
    let second: i64 = rest.get(8..10)?.parse().ok()?;
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    if seconds < 0 {
        return None;
    }
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds as u64))
}

/// Days since 1970-01-01 for a civil date.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = (month as i32 + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day as i32 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    (era * 146_097 + day_of_era - 719_468) as i64
}

/// One TLS connection, given the accepted socket.
pub fn stream(config: Arc<ServerConfig>, socket: TcpStream) -> Result<StreamOwned<rustls::ServerConnection, TcpStream>> {
    let connection = rustls::ServerConnection::new(config)
        .context("preparing the TLS connection")?;
    Ok(StreamOwned::new(connection, socket))
}
