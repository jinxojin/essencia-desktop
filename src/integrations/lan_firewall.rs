//! Layer 4 — opt-in Linux LAN firewall helper for Peer Sync.
//!
//! Pure parsing/validation/argv builders plus a non-privileged probe and
//! a direct-argv `pkexec` apply. Never a shell (`sh -c`): every step is an
//! argv vector whose first element is `pkexec`, so the exact command shown
//! in Settings is the command that runs. Unit tests cover only the pure
//! functions — they never execute `pkexec`, `ufw`, `firewall-cmd`, `ip`,
//! or modify host firewall rules.

use std::process::Command;

/// Comment attached to the UFW rule (also the human-readable marker).
pub const LAN_FIREWALL_UFW_COMMENT: &str = "Essencia LAN sync";

/// Which host firewall (if any) was detected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LanFirewallKind {
    /// No supported firewall detected (non-Linux, or neither tool present).
    #[default]
    Unknown,
    /// UFW (`ufw` on PATH).
    Ufw,
    /// firewalld (`firewall-cmd` on PATH).
    Firewalld,
}

impl LanFirewallKind {
    /// Stable id used across layers (`"ufw"` / `"firewalld"` / `"unknown"`).
    pub fn id(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ufw => "ufw",
            Self::Firewalld => "firewalld",
        }
    }

    /// Parse [`Self::id`] output; unknown ids map to `None`.
    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "ufw" => Some(Self::Ufw),
            "firewalld" => Some(Self::Firewalld),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    /// Human label shown in Settings.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Not detected",
            Self::Ufw => "UFW",
            Self::Firewalld => "firewalld",
        }
    }

    /// `true` when a supported firewall was detected.
    pub fn is_supported(self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

/// Snapshot of the non-privileged LAN firewall probe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanFirewallProbe {
    /// Detected firewall.
    pub kind: LanFirewallKind,
    /// Detected LAN subnet (network CIDR), when an RFC1918 IPv4
    /// address was found.
    pub lan_cidr: Option<String>,
    /// Exact commands previewed in Settings (and the Copy fallback),
    /// when kind + subnet are both known.
    pub command_preview: Option<String>,
    /// `true` when `pkexec` is on PATH.
    pub pkexec_available: bool,
    /// Honest one-line explanation of this probe result.
    pub detail: String,
}

impl LanFirewallProbe {
    /// An unknown probe with the given honest detail line.
    pub fn unknown(detail: impl Into<String>) -> Self {
        Self {
            kind: LanFirewallKind::Unknown,
            lan_cidr: None,
            command_preview: None,
            pkexec_available: false,
            detail: detail.into(),
        }
    }

    /// `true` when the Apply action can run (supported kind + subnet).
    pub fn can_apply(&self) -> bool {
        self.kind.is_supported() && self.lan_cidr.is_some() && self.command_preview.is_some()
    }
}

/// Strict dotted-quad IPv4 parse: four decimal octets, no leading zeros
/// (except a bare `"0"`), nothing else. Injection-shaped input fails.
pub fn parse_ipv4_strict(raw: &str) -> Option<u32> {
    let mut value: u32 = 0;
    let mut count = 0usize;
    for part in raw.split('.') {
        count += 1;
        if part.is_empty() || part.len() > 3 {
            return None;
        }
        if part.len() > 1 && part.starts_with('0') {
            return None;
        }
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let octet: u32 = part.parse().ok()?;
        if octet > 255 {
            return None;
        }
        value = (value << 8) | octet;
    }
    (count == 4).then_some(value)
}

/// Format a packed IPv4 address as a dotted quad.
pub fn format_ipv4(value: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (value >> 24) & 0xff,
        (value >> 16) & 0xff,
        (value >> 8) & 0xff,
        value & 0xff
    )
}

/// `true` for RFC1918 private addresses: 10/8, 172.16/12, 192.168/16.
pub fn is_rfc1918(value: u32) -> bool {
    let first = (value >> 24) & 0xff;
    let second = (value >> 16) & 0xff;
    first == 10 || (first == 172 && (16..=31).contains(&second)) || (first == 192 && second == 168)
}

fn subnet_mask(prefix: u32) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    }
}

/// Mask a packed IPv4 address down to its network CIDR string, when the
/// prefix is in the supported `8..=30` window and the network itself is
/// RFC1918 private. Otherwise `None`.
pub fn masked_network_cidr(ip: u32, prefix: u32) -> Option<String> {
    if !(8..=30).contains(&prefix) {
        return None;
    }
    let network = ip & subnet_mask(prefix);
    if !is_rfc1918(network) {
        return None;
    }
    Some(format!("{}/{}", format_ipv4(network), prefix))
}

/// Strictly validate a LAN CIDR (`a.b.c.d/prefix`): decimal prefix
/// `8..=30`, RFC1918 private network address (host bits must be zero —
/// `192.168.1.1/24` is refused), and nothing but digits/dots/slash.
/// Returns the normalized CIDR, or a human-readable rejection reason.
/// `0.0.0.0/0` and every public range are refused by construction.
pub fn validate_lan_cidr(raw: &str) -> Result<String, String> {
    let reject = |reason: &str| -> String { format!("invalid LAN subnet {raw:?}: {reason}") };
    let (addr, prefix_raw) = raw
        .split_once('/')
        .ok_or_else(|| reject("expected a.b.c.d/prefix"))?;
    if prefix_raw.contains('/') || prefix_raw.is_empty() {
        return Err(reject("expected a single /prefix"));
    }
    if prefix_raw.len() > 1 && prefix_raw.starts_with('0') {
        return Err(reject("prefix must not have leading zeros"));
    }
    if !prefix_raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(reject("prefix must be decimal digits only"));
    }
    let prefix: u32 = prefix_raw
        .parse()
        .map_err(|_| reject("prefix is not a number"))?;
    if !(8..=30).contains(&prefix) {
        return Err(reject("prefix must be between 8 and 30"));
    }
    let ip = parse_ipv4_strict(addr).ok_or_else(|| reject("address must be a dotted-quad IPv4"))?;
    if !is_rfc1918(ip) {
        return Err(reject("only private RFC1918 LAN subnets are allowed"));
    }
    if ip & subnet_mask(prefix) != ip {
        return Err(reject(
            "address must be the network address (host bits set)",
        ));
    }
    Ok(format!("{}/{}", format_ipv4(ip), prefix))
}

/// Parse `ip -4 -o addr` output and return the first RFC1918 LAN subnet
/// (network CIDR) found, skipping loopback, link-local, public,
/// multicast/broadcast, and `/31`–`/32` host routes. `None` when no
/// usable LAN address is present.
pub fn parse_ip_addr_output(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some(cidr) = cidr_from_ip_line(line) {
            return Some(cidr);
        }
    }
    None
}

fn cidr_from_ip_line(line: &str) -> Option<String> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    // `2: eth0    inet 192.168.1.42/24 brd ... scope global ...`
    if tokens.len() < 4 || tokens.contains(&"inet6") {
        return None;
    }
    let inet_at = tokens.iter().position(|t| *t == "inet")?;
    let iface = tokens.get(1).copied().unwrap_or("");
    if iface == "lo" {
        return None;
    }
    if tokens.contains(&"scope") && !tokens.windows(2).any(|w| w == ["scope", "global"]) {
        // Non-global scopes (e.g. host) are not LAN addresses. Lines
        // without an explicit scope still count.
        return None;
    }
    let (addr, prefix_raw) = tokens.get(inet_at + 1)?.split_once('/')?;
    let ip = parse_ipv4_strict(addr)?;
    let prefix: u32 = prefix_raw.parse().ok()?;
    let first = (ip >> 24) & 0xff;
    let second = (ip >> 16) & 0xff;
    if first == 127 || first == 0 || first >= 224 || (first == 169 && second == 254) {
        return None;
    }
    masked_network_cidr(ip, prefix)
}

/// Firewall detection precedence: UFW wins when both tools exist.
pub fn detect_kind(has_ufw: bool, has_firewall_cmd: bool) -> LanFirewallKind {
    if has_ufw {
        LanFirewallKind::Ufw
    } else if has_firewall_cmd {
        LanFirewallKind::Firewalld
    } else {
        LanFirewallKind::Unknown
    }
}

/// Inner (pre-`pkexec`) argv steps for allowing UDP from `cidr`.
/// Validates the CIDR first; the UFW step is exactly
/// `ufw allow proto udp from <subnet> comment "Essencia LAN sync"`.
pub fn build_firewall_argv(kind: LanFirewallKind, cidr: &str) -> Result<Vec<Vec<String>>, String> {
    let cidr = validate_lan_cidr(cidr)?;
    match kind {
        LanFirewallKind::Unknown => {
            Err("no supported Linux firewall detected (expected UFW or firewalld)".to_owned())
        }
        LanFirewallKind::Ufw => Ok(vec![vec![
            "ufw".to_owned(),
            "allow".to_owned(),
            "proto".to_owned(),
            "udp".to_owned(),
            "from".to_owned(),
            cidr,
            "comment".to_owned(),
            LAN_FIREWALL_UFW_COMMENT.to_owned(),
        ]]),
        LanFirewallKind::Firewalld => {
            let rich = format!(
                "rule family=\"ipv4\" source address=\"{cidr}\" protocol value=\"udp\" accept"
            );
            Ok(vec![
                vec![
                    "firewall-cmd".to_owned(),
                    "--permanent".to_owned(),
                    format!("--add-rich-rule={rich}"),
                ],
                vec!["firewall-cmd".to_owned(), "--reload".to_owned()],
            ])
        }
    }
}

/// Full direct-argv `pkexec` steps: each step's first element is
/// `pkexec`, followed by the inner firewall command. Never a shell.
pub fn build_pkexec_argv(kind: LanFirewallKind, cidr: &str) -> Result<Vec<Vec<String>>, String> {
    let steps = build_firewall_argv(kind, cidr)?;
    Ok(steps
        .into_iter()
        .map(|mut step| {
            let mut argv = vec!["pkexec".to_owned()];
            argv.append(&mut step);
            argv
        })
        .collect())
}

/// Minimal POSIX single-quote escaping for preview display: safe tokens
/// pass through, everything else is wrapped in single quotes with
/// embedded quotes escaped (`'\''`).
pub fn shell_quote_arg(arg: &str) -> String {
    let safe = !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'=' | b'@' | b'%' | b'+' | b',' | b':' | b'.' | b'/'
                )
        });
    if safe {
        return arg.to_owned();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

/// Exact command preview shown in Settings and handed to the clipboard
/// fallback. One line per step. The CIDR is validated first, so the
/// interpolated text can never carry shell metacharacters.
pub fn format_command_preview(kind: LanFirewallKind, cidr: &str) -> Result<String, String> {
    let cidr = validate_lan_cidr(cidr)?;
    match kind {
        LanFirewallKind::Unknown => {
            Err("no supported Linux firewall detected (expected UFW or firewalld)".to_owned())
        }
        LanFirewallKind::Ufw => Ok(format!(
            "pkexec ufw allow proto udp from {cidr} comment \"{LAN_FIREWALL_UFW_COMMENT}\""
        )),
        LanFirewallKind::Firewalld => {
            let steps = build_pkexec_argv(kind, &cidr)?;
            Ok(steps
                .iter()
                .map(|argv| {
                    argv.iter()
                        .map(|arg| shell_quote_arg(arg))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
    }
}

/// Honest mapping of a `pkexec` run's exit code + output to a result.
/// Exit 0 succeeds; 126 means Polkit authorization was dismissed/cancelled
/// or no agent could answer; 127 means the helper itself could not run
/// (missing Polkit agent/binary or firewall command not found). Any
/// other non-zero code carries the command's own output as the reason.
pub fn interpret_pkexec_output(
    exit_code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<String, String> {
    let detail_parts: Vec<&str> = [stdout.trim(), stderr.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let detail = detail_parts.join("; ");
    match exit_code {
        Some(0) => Ok(if detail.is_empty() {
            "Firewall rule applied.".to_owned()
        } else {
            detail
        }),
        Some(126) => Err(append_detail(
            "Firewall change cancelled: Polkit authorization was dismissed or no \
             authentication agent is running (pkexec exit 126). Copy the command \
             below and run it in a terminal instead.",
            &detail,
        )),
        Some(127) => Err(append_detail(
            "Firewall change could not run: the Polkit agent or the firewall \
             command is unavailable (pkexec exit 127). Copy the command below \
             and run it in a terminal instead.",
            &detail,
        )),
        Some(code) => Err(append_detail(
            &format!("Firewall command failed (exit {code})."),
            &detail,
        )),
        None => Err(append_detail(
            "Firewall command was terminated before it finished.",
            &detail,
        )),
    }
}

fn append_detail(headline: &str, detail: &str) -> String {
    if detail.is_empty() {
        headline.to_owned()
    } else {
        format!("{headline} {detail}")
    }
}

fn binary_on_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| {
        let candidate = dir.join(name);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            candidate
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        {
            candidate.is_file()
        }
    })
}

/// IPv4 addresses of this host (`ip -4 -o addr show`), non-privileged.
/// `Err` carries an honest reason when `ip` is missing or fails.
fn detect_lan_cidr() -> Result<Option<String>, String> {
    let output = Command::new("ip")
        .args(["-4", "-o", "addr", "show"])
        .output()
        .map_err(|err| format!("could not run `ip -4 -o addr show`: {err}"))?;
    if !output.status.success() {
        let err_text = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if err_text.is_empty() {
            format!(
                "`ip -4 -o addr show` exited with {}",
                output
                    .status
                    .code()
                    .map_or("signal".to_owned(), |c| c.to_string())
            )
        } else {
            format!("`ip -4 -o addr show` failed: {err_text}")
        });
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_ip_addr_output(&text))
}

/// Non-privileged probe: which firewall is present, which LAN subnet
/// this host sits on, and the exact preview command. Runs no privileged
/// command and changes nothing.
pub fn probe_lan_firewall() -> LanFirewallProbe {
    if std::env::consts::OS != "linux" {
        return LanFirewallProbe::unknown("LAN firewall helper is available on Linux only.");
    }
    let kind = detect_kind(binary_on_path("ufw"), binary_on_path("firewall-cmd"));
    let pkexec_available = binary_on_path("pkexec");
    let (lan_cidr, ip_note) = match detect_lan_cidr() {
        Ok(cidr) => (cidr, None),
        Err(err) => (None, Some(err)),
    };
    let command_preview = match (kind, lan_cidr.as_deref()) {
        (k, Some(cidr)) if k.is_supported() => format_command_preview(k, cidr).ok(),
        _ => None,
    };
    let detail = if let Some(note) = ip_note {
        format!("Could not detect a LAN subnet: {note}")
    } else {
        match (kind, lan_cidr.as_deref()) {
            (LanFirewallKind::Unknown, Some(cidr)) => format!(
                "LAN subnet {cidr} detected, but no supported firewall \
                 (UFW or firewalld) was found on this system."
            ),
            (k, Some(cidr)) => format!("{} detected · LAN subnet {cidr}.", k.label()),
            (k, None) => format!(
                "{} detected, but no private LAN IPv4 subnet was found.",
                k.label()
            ),
        }
    };
    LanFirewallProbe {
        kind,
        lan_cidr,
        command_preview,
        pkexec_available,
        detail,
    }
}

/// Apply the LAN firewall rule via direct-argv `pkexec` (never a shell).
/// Blocking: callers on async runtimes must use `spawn_blocking`.
/// Returns a human summary of the helper output on success.
///
/// Linux-only: `pkexec`/`ufw`/`firewall-cmd` exist nowhere else, so
/// non-Linux targets return an honest error instead of trying to spawn a
/// binary that is absent (mirroring [`probe_lan_firewall`]).
pub fn apply_lan_firewall(kind: LanFirewallKind, cidr: &str) -> Result<String, String> {
    if std::env::consts::OS != "linux" {
        return Err(format!(
            "LAN firewall rules can only be applied on Linux (running on {}). \
             Allow Essencia's LAN sync traffic in this system's firewall UI instead.",
            std::env::consts::OS
        ));
    }
    let steps = build_pkexec_argv(kind, cidr)?;
    let cidr = validate_lan_cidr(cidr)?;
    let mut summaries: Vec<String> = Vec::new();
    for argv in &steps {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| "empty firewall command".to_owned())?;
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|err| {
                format!("could not run `{program}`: {err}. Copy the command and run it in a terminal instead.")
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let summary = interpret_pkexec_output(output.status.code(), &stdout, &stderr)
            .map_err(|err| format!("{err} Command preview: {}", preview_line(kind, &cidr)))?;
        if !summary.is_empty() && summary != "Firewall rule applied." {
            summaries.push(summary);
        }
    }
    let extra = if summaries.is_empty() {
        String::new()
    } else {
        format!(" ({})", summaries.join("; "))
    };
    Ok(format!(
        "Allowed incoming UDP from {cidr} for LAN sync via {} (pkexec){extra}.",
        kind.label()
    ))
}

fn preview_line(kind: LanFirewallKind, cidr: &str) -> String {
    format_command_preview(kind, cidr).unwrap_or_else(|_| format!("pkexec via {}", kind.label()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_IP: &str = "\
1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever preferred_lft forever
2: eth0    inet 192.168.1.42/24 brd 192.168.1.255 scope global dynamic eth0\\       valid_lft 85000sec preferred_lft 85000sec
3: wg0    inet 10.8.0.2/32 scope global wg0\\       valid_lft forever preferred_lft forever
";

    #[test]
    fn parse_ip_addr_output_masks_to_the_lan_network() {
        assert_eq!(
            parse_ip_addr_output(SAMPLE_IP).as_deref(),
            Some("192.168.1.0/24")
        );
        assert_eq!(
            parse_ip_addr_output("2: eth0 inet 10.3.4.5/8 scope global eth0").as_deref(),
            Some("10.0.0.0/8")
        );
        assert_eq!(
            parse_ip_addr_output("2: wlan0 inet 172.20.5.9/16 scope global wlan0").as_deref(),
            Some("172.20.0.0/16")
        );
        assert_eq!(
            masked_network_cidr(parse_ipv4_strict("192.168.1.42").unwrap(), 24).as_deref(),
            Some("192.168.1.0/24")
        );
    }

    #[test]
    fn parse_ip_addr_output_skips_loopback_link_local_public_and_host_routes() {
        let output = "\
1: lo inet 127.0.0.1/8 scope host lo
2: eth0 inet 169.254.9.9/16 scope global eth0
3: eth1 inet 8.8.8.8/32 scope global eth1
4: eth2 inet6 fe80::1/64 scope link eth2
5: eth3 inet 192.168.7.7/32 scope global eth3
6: eth4 inet 172.31.255.254/31 scope global eth4
";
        assert_eq!(parse_ip_addr_output(output), None);
        // A later usable private address still wins over earlier skips.
        let mixed = format!("{output}7: eth5 inet 10.1.2.3/24 scope global eth5\n");
        assert_eq!(parse_ip_addr_output(&mixed).as_deref(), Some("10.1.2.0/24"));
        assert_eq!(parse_ip_addr_output(""), None);
        assert_eq!(parse_ip_addr_output("no addresses here"), None);
    }

    #[test]
    fn validate_lan_cidr_accepts_private_network_boundaries() {
        assert_eq!(
            validate_lan_cidr("192.168.1.0/24").unwrap(),
            "192.168.1.0/24"
        );
        assert_eq!(validate_lan_cidr("10.0.0.0/8").unwrap(), "10.0.0.0/8");
        assert_eq!(validate_lan_cidr("172.16.0.0/12").unwrap(), "172.16.0.0/12");
        assert_eq!(validate_lan_cidr("172.31.0.0/16").unwrap(), "172.31.0.0/16");
        assert_eq!(
            validate_lan_cidr("192.168.1.4/30").unwrap(),
            "192.168.1.4/30"
        );
    }

    #[test]
    fn validate_lan_cidr_rejects_public_wide_and_host_bits() {
        for bad in [
            "0.0.0.0/0",
            "8.8.8.0/24",
            "1.2.3.0/24",
            "172.32.0.0/16",
            "192.168.1.1/24",
            "192.168.1.0/7",
            "192.168.1.0/31",
            "192.168.1.0/32",
            "192.168.1.0/33",
            "192.168.1.0/-1",
            "192.168.1.0/024",
            "192.168.01.0/24",
            "192.168.1.256/24",
            "192.168.1/24",
            "192.168.1.0",
            "192.168.1.0/24/8",
            " 192.168.1.0/24",
            "192.168.1.0/24 ",
            "192.168.1.0/24; rm -rf /",
            "192.168.1.0/24 && id",
            "$(id)/24",
            "",
        ] {
            assert!(validate_lan_cidr(bad).is_err(), "must reject {bad:?}");
        }
    }

    #[test]
    fn strict_ipv4_and_rfc1918_ranges() {
        assert_eq!(parse_ipv4_strict("0.0.0.0"), Some(0));
        assert_eq!(parse_ipv4_strict("192.168.001.1"), None);
        assert_eq!(parse_ipv4_strict("192.168.1"), None);
        assert_eq!(parse_ipv4_strict("192.168.1.1.1"), None);
        assert_eq!(parse_ipv4_strict("a.b.c.d"), None);
        assert!(is_rfc1918(parse_ipv4_strict("10.9.9.9").unwrap()));
        assert!(is_rfc1918(parse_ipv4_strict("172.31.0.1").unwrap()));
        assert!(!is_rfc1918(parse_ipv4_strict("172.32.0.1").unwrap()));
        assert!(!is_rfc1918(parse_ipv4_strict("192.169.0.1").unwrap()));
        assert!(!is_rfc1918(parse_ipv4_strict("169.254.0.1").unwrap()));
    }

    #[test]
    fn ufw_pkexec_argv_is_exact_and_never_a_shell() {
        assert_eq!(
            build_pkexec_argv(LanFirewallKind::Ufw, "192.168.1.0/24").unwrap(),
            vec![vec![
                "pkexec".to_owned(),
                "ufw".to_owned(),
                "allow".to_owned(),
                "proto".to_owned(),
                "udp".to_owned(),
                "from".to_owned(),
                "192.168.1.0/24".to_owned(),
                "comment".to_owned(),
                "Essencia LAN sync".to_owned(),
            ]]
        );
        assert_eq!(
            build_firewall_argv(LanFirewallKind::Ufw, "10.0.0.0/8").unwrap()[0][0],
            "ufw"
        );
    }

    #[test]
    fn firewalld_pkexec_argv_carries_the_rich_rule_and_reload() {
        assert_eq!(
            build_pkexec_argv(LanFirewallKind::Firewalld, "192.168.1.0/24").unwrap(),
            vec![
                vec![
                    "pkexec".to_owned(),
                    "firewall-cmd".to_owned(),
                    "--permanent".to_owned(),
                    "--add-rich-rule=rule family=\"ipv4\" source \
                     address=\"192.168.1.0/24\" protocol value=\"udp\" accept"
                        .to_owned(),
                ],
                vec![
                    "pkexec".to_owned(),
                    "firewall-cmd".to_owned(),
                    "--reload".to_owned(),
                ],
            ]
        );
    }

    #[test]
    fn builders_reject_unknown_kind_and_bad_cidr() {
        assert!(build_pkexec_argv(LanFirewallKind::Unknown, "192.168.1.0/24").is_err());
        assert!(build_pkexec_argv(LanFirewallKind::Ufw, "0.0.0.0/0").is_err());
        assert!(build_pkexec_argv(LanFirewallKind::Firewalld, "8.8.8.0/24").is_err());
        assert!(build_firewall_argv(LanFirewallKind::Ufw, "192.168.1.1/24").is_err());
    }

    #[test]
    fn command_preview_is_the_exact_copied_command() {
        assert_eq!(
            format_command_preview(LanFirewallKind::Ufw, "192.168.1.0/24").unwrap(),
            "pkexec ufw allow proto udp from 192.168.1.0/24 comment \"Essencia LAN sync\""
        );
        let firewalld =
            format_command_preview(LanFirewallKind::Firewalld, "192.168.1.0/24").unwrap();
        assert_eq!(
            firewalld,
            "pkexec firewall-cmd --permanent '--add-rich-rule=rule family=\"ipv4\" \
             source address=\"192.168.1.0/24\" protocol value=\"udp\" accept'\n\
             pkexec firewall-cmd --reload"
        );
        assert!(format_command_preview(LanFirewallKind::Unknown, "192.168.1.0/24").is_err());
        assert!(format_command_preview(LanFirewallKind::Ufw, "192.168.1.0/24; id").is_err());
    }

    #[test]
    fn shell_quote_arg_quotes_only_unsafe_tokens() {
        assert_eq!(shell_quote_arg("ufw"), "ufw");
        assert_eq!(shell_quote_arg("192.168.1.0/24"), "192.168.1.0/24");
        assert_eq!(shell_quote_arg("--reload"), "--reload");
        assert_eq!(shell_quote_arg("Essencia LAN sync"), "'Essencia LAN sync'");
        assert_eq!(shell_quote_arg("it's"), "'it'\\''s'");
        assert_eq!(shell_quote_arg(""), "''");
    }

    #[test]
    fn pkexec_exit_codes_map_to_honest_feedback() {
        assert_eq!(
            interpret_pkexec_output(Some(0), "Rule added\n", "").unwrap(),
            "Rule added"
        );
        assert_eq!(
            interpret_pkexec_output(Some(0), "", "").unwrap(),
            "Firewall rule applied."
        );
        let cancelled = interpret_pkexec_output(Some(126), "", "dismissed").unwrap_err();
        assert!(
            cancelled.contains("126") && cancelled.contains("Copy the command"),
            "{cancelled}"
        );
        let missing = interpret_pkexec_output(Some(127), "", "").unwrap_err();
        assert!(
            missing.contains("127") && missing.contains("Copy the command"),
            "{missing}"
        );
        let failed = interpret_pkexec_output(Some(1), "", "ERROR: bad").unwrap_err();
        assert!(
            failed.contains("exit 1") && failed.contains("ERROR: bad"),
            "{failed}"
        );
        assert!(
            interpret_pkexec_output(None, "", "")
                .unwrap_err()
                .contains("terminated")
        );
    }

    #[test]
    fn detect_kind_prefers_ufw_and_round_trips_ids() {
        assert_eq!(detect_kind(true, true), LanFirewallKind::Ufw);
        assert_eq!(detect_kind(true, false), LanFirewallKind::Ufw);
        assert_eq!(detect_kind(false, true), LanFirewallKind::Firewalld);
        assert_eq!(detect_kind(false, false), LanFirewallKind::Unknown);
        for kind in [
            LanFirewallKind::Ufw,
            LanFirewallKind::Firewalld,
            LanFirewallKind::Unknown,
        ] {
            assert_eq!(LanFirewallKind::from_id(kind.id()), Some(kind));
        }
        assert_eq!(LanFirewallKind::from_id("nftables"), None);
        assert!(LanFirewallKind::Ufw.is_supported());
        assert!(!LanFirewallKind::Unknown.is_supported());
    }

    #[test]
    fn probe_can_apply_requires_kind_subnet_and_preview() {
        let mut probe = LanFirewallProbe {
            kind: LanFirewallKind::Ufw,
            lan_cidr: Some("192.168.1.0/24".to_owned()),
            command_preview: Some("pkexec ufw …".to_owned()),
            pkexec_available: true,
            detail: "ok".to_owned(),
        };
        assert!(probe.can_apply());
        probe.command_preview = None;
        assert!(!probe.can_apply());
        probe.command_preview = Some("pkexec ufw …".to_owned());
        probe.kind = LanFirewallKind::Unknown;
        assert!(!probe.can_apply());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn apply_guard_is_silent_on_linux() {
        // Unsupported kind must fail on the kind, not on the OS guard.
        let err = apply_lan_firewall(LanFirewallKind::Unknown, "192.168.1.0/24")
            .expect_err("an unsupported firewall kind must never be applied");
        assert!(!err.contains("only be applied on Linux"));
        assert!(err.contains("no supported Linux firewall"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn apply_is_refused_off_linux() {
        let err = apply_lan_firewall(LanFirewallKind::Ufw, "192.168.1.0/24")
            .expect_err("LAN firewall helpers (pkexec/ufw) do not exist off Linux");
        assert!(err.contains("only be applied on Linux"));
    }
}
