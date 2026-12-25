//! Cross-platform best-effort desktop notifications (Layer 4).
//!
//! Dispatches direct-argv OS commands (never a shell) on Linux (`notify-send`),
//! macOS (`osascript`), and Windows (`powershell.exe` WinRT toast with
//! XML-escaped environment variables). Pure `std`/`tokio`; unit tests never
//! spawn real notifications.

/// PowerShell script that reads notification strings from process environment
/// variables, XML-escapes both values, and displays a WinRT toast.
pub const WINDOWS_TOAST_SCRIPT: &str = concat!(
    "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; ",
    "[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; ",
    "$title = [System.Security.SecurityElement]::Escape($env:ESSENCIA_NOTIFY_TITLE); ",
    "$body = [System.Security.SecurityElement]::Escape($env:ESSENCIA_NOTIFY_BODY); ",
    "$xml = New-Object Windows.Data.Xml.Dom.XmlDocument; ",
    "$xml.LoadXml(\"<toast><visual><binding template='ToastGeneric'><text>$title</text><text>$body</text></binding></visual></toast>\"); ",
    "$toast = [Windows.UI.Notifications.ToastNotification]::new($xml); ",
    "[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Essencia').Show($toast);"
);

/// Direct-argv command specification: `(program, args, env_vars)`.
pub type NotificationCommand = (&'static str, Vec<String>, Vec<(&'static str, String)>);

/// Build the OS-native notification command `(program, args, env_vars)`.
///
/// Untrusted `title` and `body` values are always passed either after `--` as
/// direct argv items (Linux/macOS) or via environment variables that the script
/// XML-escapes (Windows) — never interpolated into a shell or script string.
pub fn notification_command(os: &str, title: &str, body: &str) -> Option<NotificationCommand> {
    match os {
        "linux" => Some((
            "notify-send",
            vec![
                "--app-name".to_owned(),
                "Essencia".to_owned(),
                "--".to_owned(),
                title.to_owned(),
                body.to_owned(),
            ],
            Vec::new(),
        )),
        "macos" => Some((
            "osascript",
            vec![
                "-e".to_owned(),
                "on run argv".to_owned(),
                "-e".to_owned(),
                "display notification (item 2 of argv) with title (item 1 of argv)".to_owned(),
                "-e".to_owned(),
                "end run".to_owned(),
                "--".to_owned(),
                title.to_owned(),
                body.to_owned(),
            ],
            Vec::new(),
        )),
        "windows" => Some((
            "powershell.exe",
            vec![
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-WindowStyle".to_owned(),
                "Hidden".to_owned(),
                "-Command".to_owned(),
                WINDOWS_TOAST_SCRIPT.to_owned(),
            ],
            vec![
                ("ESSENCIA_NOTIFY_TITLE", title.to_owned()),
                ("ESSENCIA_NOTIFY_BODY", body.to_owned()),
            ],
        )),
        _ => None,
    }
}

/// Spawn a non-blocking, best-effort OS desktop notification.
///
/// Compiled as a no-op under `#[cfg(test)]` so unit tests never pop real
/// desktop notifications. All spawn errors are ignored.
pub fn send_os_notification(title: &str, body: &str) {
    #[cfg(test)]
    {
        let _ = (title, body);
    }
    #[cfg(not(test))]
    {
        let Some((program, args, envs)) = notification_command(std::env::consts::OS, title, body)
        else {
            return;
        };
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args);
        for (key, value) in envs {
            cmd.env(key, value);
        }
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = cmd.spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADVERSARIAL_TITLE: &str = "Title \"$()<>'\nLine2";
    const ADVERSARIAL_BODY: &str = "Body \"$()<>'\nLine2";

    #[test]
    fn linux_uses_notify_send_with_end_of_options_separator() {
        let (program, args, envs) =
            notification_command("linux", ADVERSARIAL_TITLE, ADVERSARIAL_BODY)
                .expect("linux command");
        assert_eq!(program, "notify-send");
        assert_eq!(
            args,
            vec![
                "--app-name",
                "Essencia",
                "--",
                ADVERSARIAL_TITLE,
                ADVERSARIAL_BODY,
            ]
        );
        assert!(envs.is_empty());
    }

    #[test]
    fn macos_uses_osascript_argv_handler() {
        let (program, args, envs) =
            notification_command("macos", ADVERSARIAL_TITLE, ADVERSARIAL_BODY)
                .expect("macos command");
        assert_eq!(program, "osascript");
        assert_eq!(
            args,
            vec![
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                "--",
                ADVERSARIAL_TITLE,
                ADVERSARIAL_BODY,
            ]
        );
        assert!(envs.is_empty());
    }

    #[test]
    fn windows_passes_escaped_toast_inputs_via_env_vars() {
        let (program, args, envs) =
            notification_command("windows", ADVERSARIAL_TITLE, ADVERSARIAL_BODY)
                .expect("windows command");
        assert_eq!(program, "powershell.exe");
        assert_eq!(
            args,
            vec![
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                WINDOWS_TOAST_SCRIPT,
            ]
        );
        let script = &args[5];
        assert!(script.contains("[System.Security.SecurityElement]::Escape("));
        assert!(script.contains("Windows.UI.Notifications.ToastNotificationManager"));
        assert!(!script.contains(ADVERSARIAL_TITLE));
        assert!(!script.contains(ADVERSARIAL_BODY));
        assert_eq!(
            envs,
            vec![
                ("ESSENCIA_NOTIFY_TITLE", ADVERSARIAL_TITLE.to_owned()),
                ("ESSENCIA_NOTIFY_BODY", ADVERSARIAL_BODY.to_owned()),
            ]
        );
    }

    #[test]
    fn unsupported_os_returns_none() {
        assert_eq!(
            notification_command("freebsd", ADVERSARIAL_TITLE, ADVERSARIAL_BODY),
            None
        );
    }
}
