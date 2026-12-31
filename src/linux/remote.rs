//! Commands for status bars, scripts and shortcuts. They talk to the running
//! copy, so there is always one program in charge of the fans.
//!
//!   omen-control --status            readings and profiles as one line of JSON
//!   omen-control --profile <name>    auto, eco, manual, performance or curve
use crate::platform;
use crate::worker::{Command, Handle, Snapshot};
use omen_core::controller::blocked;
use omen_core::policy::{FanSettings, Profile};
use serde_json::json;

const NOT_RUNNING: i32 = 3;

fn name(p: Profile) -> String {
    p.label().to_lowercase()
}

/// Returns the exit code when the command line held one of our commands.
pub fn from_command_line() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let request = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--status"] => "status".to_string(),
        ["--profile", p] if Profile::ALL.iter().any(|x| name(*x) == p.to_lowercase()) => {
            format!("profile {}", p.to_lowercase())
        }
        ["--profile", ..] => {
            eprintln!("Usage: omen-control --profile {}", Profile::ALL.map(name).join("|"));
            return Some(2);
        }
        _ => return None,
    };
    let Some(answer) = platform::ask(&request) else {
        if request == "status" {
            println!("{}", json!({ "running": false }));
        } else {
            eprintln!("Omen Control is not running. Start it with: omen-control --background");
        }
        return Some(NOT_RUNNING);
    };
    match answer.strip_prefix("error ") {
        Some(e) => {
            eprintln!("{e}");
            Some(1)
        }
        None => {
            println!("{answer}");
            Some(0)
        }
    }
}

pub fn serve(handle: Handle) {
    platform::answer_with(move |request| {
        let s = handle.snapshot();
        match request.split_once(' ') {
            None if request == "status" => status(&s).to_string(),
            Some(("profile", wanted)) => match Profile::ALL.into_iter().find(|p| name(*p) == wanted) {
                None => "error unknown profile".into(),
                Some(p) => match refusal(&s, p) {
                    Some(why) => format!("error {why}"),
                    None => {
                        handle.send(Command::Profile(p));
                        "ok".into()
                    }
                },
            },
            _ => "error unknown command".into(),
        }
    });
}

/// Why a profile cannot be used right now.
fn refusal(s: &Snapshot, profile: Profile) -> Option<&'static str> {
    if !s.service {
        return Some("The fan service is off. Turn it on in Settings.");
    }
    let saved = s.settings.as_ref().map(|x| x.fans.clone()).unwrap_or_default();
    blocked(&s.status, &FanSettings { profile, ..saved })
}

fn status(s: &Snapshot) -> serde_json::Value {
    let st = &s.status;
    let active = st.active.as_ref().map_or(Profile::Auto, |a| a.profile);
    json!({
        "running": true,
        "ready": st.ready && s.service,
        "profile": name(active),
        "profiles": Profile::ALL.map(|p| json!({
            "name": name(p), "label": p.label(), "available": refusal(s, p).is_none(),
        })),
        "rpm": st.rpm,
        "target_rpm": st.target_rpm,
        "cpu_temp": st.cpu_temp,
        "gpu_temp": st.gpu_temp,
        "gpu_asleep": st.gpu_asleep,
        "boost": st.boost,
        "message": st.message,
        "error": st.error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_names_match_the_commands() {
        let s = status(&Snapshot::default());
        assert_eq!((&s["running"], &s["ready"], &s["profile"]), (&json!(true), &json!(false), &json!("auto")));
        for p in s["profiles"].as_array().unwrap() {
            assert!(Profile::ALL.iter().any(|x| name(*x) == p["name"].as_str().unwrap()));
            assert_eq!(p["available"], json!(false));
        }
    }
}
