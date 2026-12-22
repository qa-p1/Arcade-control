//! Command line (CLI-1…CLI-5 and SPEC §9).

use std::path::PathBuf;

pub const USAGE: &str = "Arcade Control

USAGE
  arcade-control                        Open the full app (or bring it forward)
  arcade-control --toggle apps|processes
                                        Show or hide a popup (what the shortcuts run)
  arcade-control --show [apps|processes|storage|<page>] [--query TEXT] [--path FOLDER]
  arcade-control --check-updates        Check for updates and exit (the daily check)
  arcade-control --keeper               Hold the shortcuts (started at login where needed)
  arcade-control --serve               Answer Link without a window (how peers start it); exits after 20 s idle
  arcade-control --history              Record the last hour of process history (only with that setting on)
  arcade-control --status               One line of JSON; never opens a window
  arcade-control --version
  arcade-control --arcade-manifest
  arcade-control --arcade-invoke        Serve one Link action on stdin (headless)
  arcade-control --install [--silent] [--no-launch] [--channel stable|nightly] [--keep-download]
  arcade-control --uninstall [--remove-data] | --repair | --integration-status
  arcade-control --settings             Open Settings
  arcade-control --background           Same as --keeper (what login items run)
  arcade-control --restart              Restart the running instance (it finishes running jobs first)
  arcade-control --quit
  arcade-control --help";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Popup {
    Apps,
    Processes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    /// The full app, optionally on a page, searching, or at a folder.
    Show {
        page: Option<String>,
        query: Option<String>,
        path: Option<PathBuf>,
    },
    Toggle(Popup),
    /// No window: serve Link until a command or job arrives (`launch.background`).
    Serve,
    CheckUpdates,
    Keeper,
    History,
    Status,
    Version,
    Manifest,
    Invoke,
    /// `--elevated <plan.json>` (Windows; the elevated side of a job).
    Elevated(PathBuf),
    /// `--install [--silent] [--no-launch] [--channel stable|nightly] [--keep-download]` (Link SPEC's install
    /// contract; Arcade Tools passes `--install --silent --channel <c> --no-launch`).
    Install {
        channel: String,
        keep_download: bool,
        /// Start the installed copy afterwards (the default; `--no-launch` leaves it).
        launch: bool,
    },
    Uninstall {
        remove_data: bool,
    },
    Repair,
    IntegrationStatus,
    Quit,
    Restart,
    Help,
}

pub fn parse(args: &[String]) -> Result<Cmd, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let popup = |s: &str| match s {
        "apps" => Ok(Popup::Apps),
        "processes" => Ok(Popup::Processes),
        o => Err(format!("unknown popup {o:?}")),
    };
    Ok(match a.as_slice() {
        [] => Cmd::Show { page: None, query: None, path: None },
        ["--toggle"] => Cmd::Toggle(Popup::Apps),
        ["--toggle", p] => Cmd::Toggle(popup(p)?),
        ["--show", rest @ ..] => {
            let mut page = None;
            let mut query = None;
            let mut path = None;
            let mut it = rest.iter();
            while let Some(x) = it.next() {
                match *x {
                    "--query" => query = Some(it.next().ok_or("--query needs text")?.to_string()),
                    "--path" => path = Some(PathBuf::from(it.next().ok_or("--path needs a folder")?)),
                    p if !p.starts_with('-') && page.is_none() => page = Some(p.to_string()),
                    o => return Err(format!("unknown argument {o:?}")),
                }
            }
            Cmd::Show { page, query, path }
        }
        ["--check-updates"] => Cmd::CheckUpdates,
        ["--keeper"] => Cmd::Keeper,
        ["--history"] => Cmd::History,
        ["--serve"] => Cmd::Serve,
        ["--status"] => Cmd::Status,
        ["--version"] => Cmd::Version,
        ["--arcade-manifest"] => Cmd::Manifest,
        ["--arcade-invoke"] => Cmd::Invoke,
        ["--elevated", p] => Cmd::Elevated(PathBuf::from(p)),
        ["--install", flags @ ..] => install(flags)?,
        ["--uninstall"] | ["--uninstall", "--silent"] | ["--silent", "--uninstall"] => Cmd::Uninstall { remove_data: false },
        ["--uninstall", flags @ ..] if flags.iter().all(|f| *f == "--remove-data" || *f == "--silent") => {
            Cmd::Uninstall { remove_data: flags.contains(&"--remove-data") }
        }
        ["--repair"] => Cmd::Repair,
        ["--integration-status"] => Cmd::IntegrationStatus,
        ["--quit"] => Cmd::Quit,
        ["--restart"] => Cmd::Restart,
        ["--background"] => Cmd::Keeper,
        ["--settings"] => Cmd::Show { page: Some("settings".into()), query: None, path: None },
        ["--help" | "-h"] => Cmd::Help,
        _ => return Err(format!("unknown arguments {a:?}")),
    })
}

/// Link's install contract. Control starts the installed copy (in the tray, where its shortcuts live) unless
/// `--no-launch` says not to; --silent is the only mode it has.
fn install(flags: &[&str]) -> Result<Cmd, String> {
    let mut channel = "stable".to_string();
    let mut keep_download = false;
    let mut launch = true;
    let mut it = flags.iter();
    while let Some(f) = it.next() {
        match *f {
            "--silent" => {}
            "--no-launch" => launch = false,
            "--keep-download" => keep_download = true,
            "--channel" => match it.next().copied() {
                Some(c @ ("stable" | "nightly")) => channel = c.to_string(),
                Some(c) => return Err(format!("--channel takes stable or nightly, not {c:?}")),
                None => return Err("--channel needs stable or nightly".into()),
            },
            o => return Err(format!("unknown install argument {o:?}")),
        }
    }
    Ok(Cmd::Install { channel, keep_download, launch })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Cmd, String> {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn parses() {
        assert_eq!(p("--toggle processes").unwrap(), Cmd::Toggle(Popup::Processes));
        assert_eq!(p("--show storage --path /tmp").unwrap(), Cmd::Show { page: Some("storage".into()), query: None, path: Some("/tmp".into()) });
        assert_eq!(p("--uninstall --remove-data --silent").unwrap(), Cmd::Uninstall { remove_data: true });
        let stable = Cmd::Install { channel: "stable".into(), keep_download: false, launch: true };
        assert_eq!(p("--install").unwrap(), stable);
        assert_eq!(p("--install --silent").unwrap(), stable);
        assert_eq!(p("--install --silent --no-launch").unwrap(), Cmd::Install { channel: "stable".into(), keep_download: false, launch: false });
        assert_eq!(p("--install --keep-download").unwrap(), Cmd::Install { channel: "stable".into(), keep_download: true, launch: true });
        assert!(p("--install --channel test").is_err());
        assert!(p("--install --channel").is_err());
        assert!(p("--install --bogus").is_err());
        assert_eq!(p("--serve").unwrap(), Cmd::Serve);
        assert_eq!(p("--restart").unwrap(), Cmd::Restart);
        assert_eq!(p("--settings").unwrap(), Cmd::Show { page: Some("settings".into()), query: None, path: None });
        assert_eq!(p("--background").unwrap(), Cmd::Keeper);
        assert!(p("--bogus").is_err());
        assert!(p("--toggle nope").is_err());
    }

    /// The exact arguments Arcade Tools 1.2.0 runs a managed install with (its src/installation.rs and
    /// src/manager/operations.rs). Control 1.0.0 refused `--channel` and could not be installed through Tools.
    #[test]
    fn tools_managed_install_arguments() {
        for channel in ["stable", "nightly"] {
            let args = format!("--install --silent --channel {channel} --no-launch");
            assert_eq!(p(&args).unwrap(), Cmd::Install { channel: channel.into(), keep_download: false, launch: false });
        }
    }
}
