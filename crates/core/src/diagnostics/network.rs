//! On-demand connectivity checks for Windows and for the running Android instance.

use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;
use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_UNSPEC;

use super::Check;
use crate::guest::{AdbClient, AppManager};
use crate::{Error, Result};

pub const PROBE_URL: &str = "https://connectivitycheck.gstatic.com/generate_204";
const PROBE_HOST: &str = "connectivitycheck.gstatic.com";

/// Whether any real network adapter is connected.
fn network_available() -> bool {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    for _ in 0..4 {
        // Eight-byte units keep the list correctly aligned.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `buffer` holds at least `size` bytes.
        let result = unsafe { GetAdaptersAddresses(AF_UNSPEC.0.into(), flags, None, Some(first), &mut size) };
        if result == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if result != 0 {
            return false;
        }
        let mut next = first;
        // SAFETY: on success the buffer holds a linked list that ends with a null pointer.
        while let Some(adapter) = unsafe { next.as_ref() } {
            if adapter.OperStatus == IfOperStatusUp
                && adapter.IfType != IF_TYPE_SOFTWARE_LOOPBACK
                && adapter.IfType != IF_TYPE_TUNNEL
            {
                return true;
            }
            next = adapter.Next;
        }
        return false;
    }
    false
}

fn root_cause(error: &dyn std::error::Error) -> String {
    let mut current = error;
    while let Some(cause) = current.source() {
        current = cause;
    }
    current.to_string()
}

pub async fn check_host(ct: &CancellationToken) -> Result<Vec<Check>> {
    let checks = async {
        let connected = network_available();
        let mut checks = vec![Check::new(
            "Windows network connection",
            connected,
            if connected { "A network adapter is connected." } else { "No network adapter is connected." },
        )];

        let watch = Instant::now();
        checks.push(match tokio::net::lookup_host((PROBE_HOST, 443)).await {
            Ok(mut addresses) => {
                let first = addresses.next().map(|a| a.ip().to_string()).unwrap_or_default();
                let detail = format!("{PROBE_HOST} → {first} in {} ms", watch.elapsed().as_millis());
                Check::new("Windows DNS", true, detail)
            }
            Err(error) => Check::new("Windows DNS", false, error.to_string()),
        });

        let watch = Instant::now();
        let response = async {
            let client = reqwest::Client::builder().timeout(Duration::from_secs(12)).build()?;
            client.get(PROBE_URL).send().await
        }
        .await;
        checks.push(match response {
            Ok(response) => {
                let code = response.status().as_u16();
                let detail = format!("HTTP {code} in {} ms", watch.elapsed().as_millis());
                Check::new("Windows HTTPS", code == 204, detail)
            }
            Err(error) => Check::new("Windows HTTPS", false, root_cause(&error)),
        });
        checks
    };
    tokio::select! {
        _ = ct.cancelled() => Err(Error::Cancelled),
        checks = checks => Ok(checks),
    }
}

pub async fn check_guest(adb: &AdbClient, apps: &AppManager, ct: &CancellationToken) -> Result<Vec<Check>> {
    let mut checks = Vec::new();

    let addresses = adb.shell_with("ip -4 -o addr show", Duration::from_secs(30), ct).await?;
    let interfaces: Vec<String> = addresses
        .output
        .split('\n')
        .map(|line| line.split(' ').filter(|p| !p.is_empty()).collect::<Vec<_>>())
        .filter(|parts| parts.len() > 3 && parts[1] != "lo")
        .map(|parts| format!("{} {}", parts[1], parts[3]))
        .collect();
    checks.push(Check::new(
        "Android virtual network",
        !interfaces.is_empty(),
        if interfaces.is_empty() {
            "Android has no network address. Wait a moment after boot, then try again.".to_string()
        } else {
            interfaces.join(", ")
        },
    ));

    let validated = is_validated(adb, ct).await?;
    checks.push(Check::new(
        "Android reports internet",
        validated,
        if validated {
            "The default network is validated."
        } else {
            "Android has not validated an internet connection."
        },
    ));

    let (dns, code, error) = parse_probe(&apps.run_helper(&format!("net {PROBE_URL}"), ct).await?);
    let failure = error.unwrap_or_else(|| "No answer.".into());
    checks.push(Check::new("Android DNS", dns.is_some(), dns.unwrap_or_else(|| failure.clone())));
    checks.push(Check::new("Android HTTPS", code == Some(204), code.map_or(failure, |c| format!("HTTP {c}"))));
    Ok(checks)
}

/// Android's own verdict, from its connectivity service.
pub async fn is_validated(adb: &AdbClient, ct: &CancellationToken) -> Result<bool> {
    let command =
        "dumpsys connectivity 2>/dev/null | grep -E '^Active default network|NetworkAgentInfo\\{' | head -n 12";
    let result = adb.shell_with(command, Duration::from_secs(30), ct).await?;
    Ok(parse_validated(&result.output))
}

pub fn parse_validated(dump: &str) -> bool {
    let lines: Vec<&str> = dump.split('\n').map(str::trim).collect();
    let id = lines.iter().find_map(|l| l.strip_prefix("Active default network:")).map_or("", str::trim);
    if id.is_empty() || id == "none" {
        return false;
    }
    let network = format!("network{{{id}}}");
    lines.iter().any(|l| l.starts_with("NetworkAgentInfo{") && l.contains(&network) && l.contains("VALIDATED"))
}

/// What the helper's network test found: the DNS answer, the HTTP status and any error.
pub fn parse_probe(output: &str) -> (Option<String>, Option<i32>, Option<String>) {
    let (mut dns, mut code, mut error) = (None, None, None);
    for line in output.split('\n').map(str::trim) {
        let parts: Vec<&str> = line.split(' ').collect();
        match parts[..] {
            ["DNS", address, time, ..] => dns = Some(format!("resolved to {address} in {time} ms")),
            ["HTTP", status, ..] if status.parse::<i32>().is_ok() => code = status.parse().ok(),
            ["ERR", ..] => error = Some(line.get(3..).unwrap_or_default().trim().to_string()),
            _ => {}
        }
    }
    (dns, code, error)
}
