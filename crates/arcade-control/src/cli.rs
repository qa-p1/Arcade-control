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
  arcade-control --install | --uninstall [--remove-data] | --repair | --integration-status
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
    Install,
    Uninstall {
        remove_data: bool,
    },
    Repair,
    IntegrationStatus,
    Quit,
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
        // Link's install contract passes --silent; Control never launches after
        // installing (on demand), so --no-launch is accepted and changes nothing.
        ["--install", flags @ ..] if flags.iter().all(|f| *f == "--silent" || *f == "--no-launch") => Cmd::Install,
        ["--uninstall"] | ["--uninstall", "--silent"] | ["--silent", "--uninstall"] => Cmd::Uninstall { remove_data: false },
        ["--uninstall", flags @ ..] if flags.iter().all(|f| *f == "--remove-data" || *f == "--silent") => {
            Cmd::Uninstall { remove_data: flags.contains(&"--remove-data") }
        }
        ["--repair"] => Cmd::Repair,
        ["--integration-status"] => Cmd::IntegrationStatus,
        ["--quit"] => Cmd::Quit,
        ["--background"] => Cmd::Keeper,
        ["--settings"] => Cmd::Show { page: Some("settings".into()), query: None, path: None },
        ["--help" | "-h"] => Cmd::Help,
        _ => return Err(format!("unknown arguments {a:?}")),
    })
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
        assert_eq!(p("--install --silent").unwrap(), Cmd::Install);
        assert_eq!(p("--install --silent --no-launch").unwrap(), Cmd::Install);
        assert_eq!(p("--serve").unwrap(), Cmd::Serve);
        assert!(p("--bogus").is_err());
        assert!(p("--toggle nope").is_err());
    }
}
