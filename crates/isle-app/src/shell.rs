//! Alerts for long terminal commands. `isle shell install` adds a small hook to fish and zsh;
//! it runs isle once per shell (to learn which window it is in) and once per command that
//! took at least `LONG_SECS`. Short commands cost nothing.

use crate::ipc::{AgentCall, NotifyRequest};
use std::path::Path;

const LONG_SECS: u64 = 30;
const START: &str = "# >>> isle >>>";
const END: &str = "# <<< isle <<<";

const FISH: &str = r#"# Creado por `isle shell install`; `isle shell remove` lo quita.
status is-interactive; or return
function __isle_preexec --on-event fish_preexec
    set -q __isle_seen; and return
    set -g __isle_seen 1
    command @ISLE@ shell-opened $fish_pid >/dev/null 2>&1 </dev/null &
    disown 2>/dev/null
end
function __isle_postexec --on-event fish_postexec
    set -l code $status
    test "$CMD_DURATION" -ge @MS@ 2>/dev/null; or return
    printf '%s' "$argv[1]" | command @ISLE@ command-done $fish_pid $code $CMD_DURATION >/dev/null 2>&1 &
    disown 2>/dev/null
end
"#;

const ZSH: &str = r#"zmodload zsh/datetime
__isle_preexec() {
    __isle_cmd=$1 __isle_start=$EPOCHSECONDS
    [[ -n $__isle_seen ]] && return
    __isle_seen=1
    command @ISLE@ shell-opened $$ >/dev/null 2>&1 </dev/null &!
}
__isle_precmd() {
    local code=$? start=$__isle_start
    __isle_start=
    [[ -n $start ]] && (( EPOCHSECONDS - start >= @SECS@ )) || return 0
    print -rn -- "$__isle_cmd" | command @ISLE@ command-done $$ $code $(( (EPOCHSECONDS - start) * 1000 )) >/dev/null 2>&1 &!
}
autoload -Uz add-zsh-hook
add-zsh-hook preexec __isle_preexec
add-zsh-hook precmd __isle_precmd
"#;

/// Program and subcommand only: arguments may hold passwords, and alerts are stored.
fn command_label(line: &str) -> String {
    let plain = |w: &str| {
        !w.starts_with('-')
            && w.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':' | '+'))
            && !w.contains("://")
    };
    let mut words = line
        .split_whitespace()
        .skip_while(|w| w.contains('=') || matches!(*w, "sudo" | "time" | "nohup" | "command"));
    let Some(program) = words.next().filter(|w| plain(w)) else {
        return "Comando".to_string();
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    // Only tools whose second word is a subcommand, never data.
    const SUBCOMMANDS: [&str; 16] = [
        "cargo", "npm", "pnpm", "yarn", "bun", "git", "docker", "podman", "make", "just", "go",
        "uv", "pip", "pacman", "paru", "flutter",
    ];
    let label = match words.next() {
        Some(sub) if SUBCOMMANDS.contains(&program) && plain(sub) => format!("{program} {sub}"),
        _ => program.to_string(),
    };
    label.chars().take(40).collect()
}

fn duration_label(secs: u64) -> String {
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

fn request(shell: &str) -> NotifyRequest {
    NotifyRequest {
        title: "Terminal".into(),
        app: Some("Terminal".into()),
        agent: Some(AgentCall {
            session: format!("shell-{shell}"),
            pids: crate::agents::ancestors(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// `isle shell-opened PID`: the active window is this shell's.
pub fn shell_opened(args: &[String]) {
    let [shell] = args else { return };
    let mut req = request(shell);
    if let Some(call) = &mut req.agent {
        call.prompted = true;
    }
    let _ = crate::ipc::send(&req);
}

/// `isle command-done PID STATUS MILLISECONDS`, with the command line on stdin.
pub fn command_done(args: &[String]) {
    use std::io::Read;
    let [shell, status, ms] = args else { return };
    let (Ok(status), Ok(ms)) = (status.parse::<i32>(), ms.parse::<u64>()) else {
        return;
    };
    let mut line = String::new();
    let _ = std::io::stdin().take(64 * 1024).read_to_string(&mut line);
    let took = duration_label(ms / 1000);
    let req = NotifyRequest {
        title: command_label(&line),
        body: match status {
            0 => format!("Terminó en {took}"),
            code => format!("Falló (código {code}) a los {took}"),
        },
        ..request(shell)
    };
    let _ = crate::ipc::send(&req);
}

/// `content` with isle's block replaced by `block` (or removed).
fn with_block(content: &str, block: Option<&str>) -> Result<String, String> {
    let rest = match (content.find(START), content.find(END)) {
        (None, None) => content.trim_end().to_string(),
        (Some(a), Some(b)) if a < b => {
            let after = content[b + END.len()..].trim_start_matches('\n');
            format!("{}\n\n{after}", content[..a].trim_end())
                .trim()
                .to_string()
        }
        _ => return Err("las marcas de isle están incompletas; corrígelo a mano".into()),
    };
    Ok(match block {
        Some(block) if rest.is_empty() => format!("{START}\n{block}{END}\n"),
        Some(block) => format!("{rest}\n\n{START}\n{block}{END}\n"),
        None if rest.is_empty() => String::new(),
        None => format!("{rest}\n"),
    })
}

/// `isle shell install|remove`.
pub fn run_shell_command(args: &[String]) -> Result<(), String> {
    let install = match args {
        [a] if a == "install" => true,
        [a] if a == "remove" => false,
        _ => return Err("Uso: isle shell install|remove".to_string()),
    };
    let home = dirs::home_dir().ok_or("no se encuentra tu carpeta personal")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_str().ok_or("la ruta de isle no es texto válido")?;
    let exe = format!("'{}'", exe.replace('\'', r"'\''"));
    let fill = |script: &str| {
        script
            .replace("@ISLE@", &exe)
            .replace("@MS@", &(LONG_SECS * 1000).to_string())
            .replace("@SECS@", &LONG_SECS.to_string())
    };
    let show = |path: &Path, err: std::io::Error| format!("{}: {err}", path.display());

    let fish = dirs::config_dir()
        .unwrap_or(home.join(".config"))
        .join("fish");
    let file = fish.join("conf.d/isle.fish");
    if install && fish.is_dir() {
        std::fs::create_dir_all(fish.join("conf.d")).map_err(|e| show(&file, e))?;
        std::fs::write(&file, fill(FISH)).map_err(|e| show(&file, e))?;
        println!("fish: avisos activados ({})", file.display());
    } else if !install && file.exists() {
        std::fs::remove_file(&file).map_err(|e| show(&file, e))?;
        println!("fish: avisos quitados");
    }

    let file = home.join(".zshrc");
    if file.exists() {
        let old = std::fs::read_to_string(&file).map_err(|e| show(&file, e))?;
        let new = with_block(&old, install.then(|| fill(ZSH)).as_deref())
            .map_err(|e| format!("{}: {e}", file.display()))?;
        if install || old.contains(START) {
            // Written in place: it may be a link into a dotfiles repository.
            std::fs::write(&file, new).map_err(|e| show(&file, e))?;
            println!(
                "zsh: avisos {} ({})",
                if install { "activados" } else { "quitados" },
                file.display()
            );
        }
    }
    println!("Vale para las terminales que abras a partir de ahora.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_never_show_arguments() {
        for (line, label) in [
            ("cargo build --release", "cargo build"),
            ("TOKEN=abc sudo pacman -Syu", "pacman"),
            ("curl https://user:clave@host/x", "curl"),
            ("mysql -psecreto base", "mysql"),
            ("sshpass secreto ssh host", "sshpass"),
            ("/usr/bin/make all", "make all"),
            ("git https://u:clave@h", "git"),
            ("(sleep 40; echo clave)", "Comando"),
            ("", "Comando"),
        ] {
            assert_eq!(command_label(line), label, "{line}");
        }
    }

    #[test]
    fn durations_read_well() {
        assert_eq!(duration_label(45), "45 s");
        assert_eq!(duration_label(125), "2 min 5 s");
        assert_eq!(duration_label(7260), "2 h 1 min");
    }

    #[test]
    fn the_block_is_added_once_and_removed_cleanly() {
        let mine = "export A=1\n\nalias b=c\n";
        let once = with_block(mine, Some("x\n")).unwrap();
        assert_eq!(with_block(&once, Some("x\n")).unwrap(), once);
        assert_eq!(with_block(&once, None).unwrap(), mine);
        let later = format!("{once}alias d=e\n");
        assert_eq!(
            with_block(&later, None).unwrap(),
            "export A=1\n\nalias b=c\n\nalias d=e\n"
        );
        assert!(with_block("# >>> isle >>>\nroto", None).is_err());
    }
}
