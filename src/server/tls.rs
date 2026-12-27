//! HTTPS on every address but loopback, and the certificate recweb makes for
//! itself: `/var/lib/recweb/server.{crt,key}`, made again when it has expired.
//! One that an administrator put there is used and never replaced.

use super::Socket;
use anyhow::{Context, Result};
use rustls::pki_types::{
    CertificateDer, PrivateKeyDer, PrivatePkcs1KeyDer, PrivatePkcs8KeyDer, PrivateSec1KeyDer,
};
use rustls::{ServerConfig, StreamOwned};
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::net::IpAddr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where the service keeps its certificate and key (`StateDirectory=recweb`).
pub const STATE_DIR: &str = "/var/lib/recweb";

/// Made again when the certificate has less than this left.
const RENEW_BEFORE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The organisation in the certificates recweb makes, by which it knows them
/// again. Only those are ever replaced.
const MADE_HERE: &str = "Made by recweb for this host";

/// The TLS configuration for the listener: the certificate that is there, or a
/// new one for this host's name and addresses.
pub fn server_config(dir: &Path) -> Result<Arc<ServerConfig>> {
    let cert = dir.join("server.crt");
    let key = dir.join("server.key");
    let there = |path: &Path| {
        path.try_exists()
            .with_context(|| format!("looking for {}", path.display()))
    };
    if !there(&cert)? && !there(&key)? {
        eprintln!("recweb: no certificate yet; making one for this host");
        return make(dir);
    }

    let chain = certificates(&cert);
    let first = chain.as_ref().ok().and_then(|chain| chain.first());
    let ours = first.is_some_and(|der| holds(der, MADE_HERE.as_bytes()));
    let ends = first.and_then(|der| not_after(der));
    let left = |time: Duration| ends.is_none_or(|ends| ends > SystemTime::now() + time);

    match chain.and_then(|chain| configured(chain, private_key(&key)?)) {
        Ok(config) if ours && !left(RENEW_BEFORE) => {
            eprintln!("recweb: the certificate has expired or is about to; making a new one");
            Ok(make(dir).unwrap_or_else(|error| {
                eprintln!("recweb: {error:#}; going on with the old certificate");
                config
            }))
        }
        Ok(config) => {
            if !left(Duration::ZERO) {
                eprintln!(
                    "recweb: the certificate at {} has expired. recweb did not make it and goes \
                     on using it; replace it",
                    cert.display()
                );
            }
            Ok(config)
        }
        Err(error) if ours => {
            eprintln!("recweb: {error:#}; making a new certificate");
            make(dir)
        }
        Err(error) => Err(error.context(format!(
            "the certificate in {} cannot be used, and recweb did not make it, so it is left as \
             it is. Repair it, or remove server.crt and server.key to have one made",
            dir.display()
        ))),
    }
}

fn configured(
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<Arc<ServerConfig>> {
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .context("the certificate and its key do not go together")?;
    Ok(Arc::new(config))
}

fn make(dir: &Path) -> Result<Arc<ServerConfig>> {
    let names = names()?;
    let mut params = rcgen::CertificateParams::new(names.clone())?;
    let name = &mut params.distinguished_name;
    name.push(rcgen::DnType::CommonName, names[0].clone());
    name.push(rcgen::DnType::OrganizationName, MADE_HERE);
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let (year, month, day) = today();
    params.not_before = rcgen::date_time_ymd(year, month, day);
    params.not_after = rcgen::date_time_ymd(year + 2, month, day);
    let signing = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let certificate = params.self_signed(&signing)?;

    // Both are written before either is put in place, so that a full disk
    // leaves the old pair. The certificate goes first: should this end in
    // between, it is there to say that what is missing or does not match may be
    // made again.
    let cert = dir.join("server.crt");
    let key = dir.join("server.key");
    let new_cert = write(&cert, 0o644, &certificate.pem())?;
    let new_key = write(&key, 0o600, &signing.serialize_pem())?;
    for (new, path) in [(new_cert, cert), (new_key, key)] {
        fs::rename(&new, &path).with_context(|| format!("writing {}", path.display()))?;
    }
    let key = PrivatePkcs8KeyDer::from(signing.serialize_der());
    configured(vec![certificate.der().clone()], key.into())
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

/// Write a file whole beside `path`, with this mode from the moment it exists,
/// and name it: renaming it over `path` puts it in place.
fn write(path: &Path, mode: u32, text: &str) -> Result<PathBuf> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = PathBuf::from(temporary);
    let _ = fs::remove_file(&temporary);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temporary)
        .and_then(|mut file| {
            file.set_permissions(Permissions::from_mode(mode))?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(temporary)
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

fn certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let blocks = pem_blocks(&read(path)?, "CERTIFICATE");
    if blocks.is_empty() {
        anyhow::bail!("{} holds no certificate", path.display());
    }
    Ok(blocks.into_iter().map(CertificateDer::from).collect())
}

fn private_key(path: &Path) -> Result<PrivateKeyDer<'static>> {
    let pem = read(path)?;
    let block = |label: &str| pem_blocks(&pem, label).into_iter().next();
    if let Some(der) = block("PRIVATE KEY") {
        Ok(PrivatePkcs8KeyDer::from(der).into())
    } else if let Some(der) = block("EC PRIVATE KEY") {
        Ok(PrivateSec1KeyDer::from(der).into())
    } else if let Some(der) = block("RSA PRIVATE KEY") {
        Ok(PrivatePkcs1KeyDer::from(der).into())
    } else {
        anyhow::bail!(
            "{} holds no private key this program can read",
            path.display()
        )
    }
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

/// The host's name when it can stand in a certificate, `localhost`, and every
/// address there is.
fn names() -> Result<Vec<String>> {
    let host = hostname();
    let mut names = Vec::new();
    if is_dns_name(&host) {
        names.push(host);
    } else {
        eprintln!("recweb: the host name is no DNS name; the certificate leaves it out");
    }
    names.push("localhost".to_string());
    names.extend(addresses()?.iter().map(IpAddr::to_string));
    let mut seen = std::collections::HashSet::new();
    names.retain(|name| seen.insert(name.clone()));
    Ok(names)
}

fn is_dns_name(name: &str) -> bool {
    name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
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

/// Whether these bytes are somewhere in the certificate.
fn holds(der: &[u8], bytes: &[u8]) -> bool {
    der.windows(bytes.len()).any(|window| window == bytes)
}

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
        let year = if short < 50 {
            2000 + short
        } else {
            1900 + short
        };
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
pub fn stream(
    config: Arc<ServerConfig>,
    socket: Socket,
) -> io::Result<StreamOwned<rustls::ServerConnection, Socket>> {
    let connection = rustls::ServerConnection::new(config).map_err(io::Error::other)?;
    Ok(StreamOwned::new(connection, socket))
}
