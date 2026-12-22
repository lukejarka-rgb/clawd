use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Cli,
    Desktop,
    Spotify,
    Other,
}

/// Snapshot of the processes Clawd cares about, built from
/// `ps -axww -o pid=,ppid=,args=`.
#[derive(Debug, Default)]
pub struct Processes {
    parents: HashMap<u32, u32>,
    cli: Vec<u32>,
    pub desktop_running: bool,
    pub spotify_running: bool,
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn classify(args: &str) -> Kind {
    // Bundle paths can contain spaces, so match these on the whole string.
    if args.contains("/Claude.app/Contents/MacOS/Claude") {
        return Kind::Desktop;
    }
    if args.contains("/Spotify.app/Contents/MacOS/Spotify") {
        return Kind::Spotify;
    }
    // Claude Code as embedded by the desktop app
    if args.contains("/claude.app/Contents/MacOS/claude") {
        return Kind::Cli;
    }
    let mut words = args.split_whitespace();
    let exe = basename(words.next().unwrap_or(""));
    if exe == "claude" {
        return Kind::Cli;
    }
    if exe == "node" || exe == "bun" {
        if let Some(script) = words.find(|w| !w.starts_with('-')) {
            if basename(script) == "claude" || script.ends_with("/claude-code/cli.js") {
                return Kind::Cli;
            }
        }
    }
    Kind::Other
}

impl Processes {
    pub fn parse(ps_output: &str) -> Self {
        let mut out = Self::default();
        for line in ps_output.lines() {
            let Some((pid, rest)) = line.trim_start().split_once(char::is_whitespace) else {
                continue;
            };
            let Some((ppid, args)) = rest.trim_start().split_once(char::is_whitespace) else {
                continue;
            };
            let (Ok(pid), Ok(ppid)) = (pid.parse(), ppid.parse()) else {
                continue;
            };
            out.parents.insert(pid, ppid);
            match classify(args.trim_start()) {
                Kind::Cli => out.cli.push(pid),
                Kind::Desktop => out.desktop_running = true,
                Kind::Spotify => out.spotify_running = true,
                Kind::Other => {}
            }
        }
        out
    }

    /// Claude Code sessions, not counting helpers spawned by another session.
    pub fn cli_count(&self) -> u32 {
        self.cli
            .iter()
            .filter(|pid| !self.cli.iter().any(|other| self.is_descendant(**pid, *other)))
            .count() as u32
    }

    /// True if a Claude Code session is running inside the given app.
    pub fn app_hosts_cli(&self, app_pid: u32) -> bool {
        self.cli.iter().any(|pid| self.is_descendant(*pid, app_pid))
    }

    fn is_descendant(&self, pid: u32, ancestor: u32) -> bool {
        let mut current = pid;
        for _ in 0..64 {
            match self.parents.get(&current) {
                Some(&parent) if parent == ancestor => return true,
                Some(&parent) if parent > 1 && parent != current => current = parent,
                _ => return false,
            }
        }
        false
    }
}

/// Parses `pmset -g batt` into (percent, on AC power). Desktops have no
/// battery line and report (100, true).
pub fn parse_battery(pmset_output: &str) -> (u32, bool) {
    let on_ac = !pmset_output.contains("'Battery Power'");
    let pct = pmset_output
        .lines()
        .find(|l| l.contains("InternalBattery"))
        .and_then(|l| l.split('%').next())
        .and_then(|l| l.split_whitespace().last())
        .and_then(|n| n.parse().ok())
        .unwrap_or(100);
    (pct, on_ac)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = "    1     0 /sbin/launchd
  400     1 /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal
  401   400 login -pf me
  402   401 -zsh
  403   402 claude --resume
  404   403 /Users/me/.local/bin/claude mcp serve
  500     1 /Applications/Visual Studio Code.app/Contents/MacOS/Electron
  600     1 /Applications/Spotify.app/Contents/MacOS/Spotify
  601   402 vim /Users/me/claude
";

    #[test]
    fn counts_sessions_and_hosts() {
        let p = Processes::parse(PS);
        assert_eq!(p.cli_count(), 1);
        assert!(p.app_hosts_cli(400));
        assert!(!p.app_hosts_cli(500));
        assert!(p.spotify_running);
        assert!(!p.desktop_running);
    }

    #[test]
    fn classifies_commands() {
        for (args, kind) in [
            ("/Applications/Claude.app/Contents/MacOS/Claude", Kind::Desktop),
            ("/Applications/Claude.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper --type=gpu", Kind::Other),
            ("/Users/me/Library/Application Support/Claude/claude-code/2.1/claude.app/Contents/MacOS/claude --print", Kind::Cli),
            ("node /opt/homebrew/bin/claude", Kind::Cli),
            ("node --max-old-space-size=4096 /x/@anthropic-ai/claude-code/cli.js", Kind::Cli),
            ("node server.js", Kind::Other),
            ("grep claude", Kind::Other),
        ] {
            assert_eq!(classify(args), kind, "{args}");
        }
    }

    #[test]
    fn battery() {
        assert_eq!(parse_battery("Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1234)\t18%; discharging; 1:02 remaining present: true\n"), (18, false));
        assert_eq!(parse_battery("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1234)\t100%; charged; 0:00 remaining present: true\n"), (100, true));
        assert_eq!(parse_battery("Now drawing from 'AC Power'\n"), (100, true));
    }
}
