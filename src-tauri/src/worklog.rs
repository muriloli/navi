//! Raw material for the daily time sheet: Claude Code activity and commits of one local day.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::UNIX_EPOCH;

use crate::ai::tools::{opt, Level, Tool};
use crate::claude_code::{one_line, projects_dir};
use crate::google::{civil, now_unix, utc_offset};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const GAP_SECS: i64 = 30 * 60;
const MAX_PROMPTS: usize = 15;
const PATTERN_NOTE: &str = "Apontamentos.md";

/// Inverse of `civil` (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn offset_secs() -> i64 {
    let o = utc_offset();
    let sign = if o.starts_with('-') { -1 } else { 1 };
    sign * (o[1..3].parse::<i64>().unwrap_or(0) * 3600 + o[4..6].parse::<i64>().unwrap_or(0) * 60)
}

/// `2026-11-16T14:03:22.123Z` → Unix seconds.
fn parse_utc(ts: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let days = days_from_civil(n(0..4)?, n(5..7)? as u32, n(8..10)? as u32);
    Some(days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

fn local_day(date: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| date.get(r)?.parse::<i64>().ok();
    Some(days_from_civil(n(0..4)?, n(5..7)? as u32, n(8..10)? as u32))
}

fn hhmm(local_secs: i64) -> String {
    let s = local_secs.rem_euclid(86_400);
    format!("{:02}:{:02}", s / 3600, s / 60 % 60)
}

/// Groups activity timestamps into blocks separated by gaps longer than `GAP_SECS`,
/// widened to 5-minute marks.
fn blocks(mut times: Vec<i64>) -> Vec<(i64, i64)> {
    times.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for t in times {
        match out.last_mut() {
            Some((_, end)) if t - *end <= GAP_SECS => *end = t,
            _ => out.push((t, t)),
        }
    }
    out.into_iter().map(|(a, b)| (a - a.rem_euclid(300), b + (300 - b.rem_euclid(300)) % 300)).collect()
}

fn user_text(v: &Value) -> Option<String> {
    let content = &v["message"]["content"];
    let text = match content.as_str() {
        Some(s) => s.to_owned(),
        None => content.as_array()?.iter().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" "),
    };
    let mut clean = String::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find("<system-reminder>") {
        clean.push_str(&rest[..start]);
        rest = rest[start..].find("</system-reminder>").map(|end| &rest[start + end + 18..]).unwrap_or("");
    }
    clean.push_str(rest);
    let clean = clean.trim();
    let noise = clean.is_empty() || clean.starts_with('<') || clean.starts_with('[') || clean.starts_with("This session is being continued");
    (!noise).then(|| clean.to_owned())
}

struct Session {
    cwd: String,
    title: Option<String>,
    times: Vec<i64>,
    prompts: Vec<(i64, String)>,
}

fn session(path: &Path, day: i64, offset: i64) -> Option<Session> {
    let content = std::fs::read_to_string(path).ok()?;
    let mut s = Session { cwd: String::new(), title: None, times: Vec::new(), prompts: Vec::new() };
    for line in content.lines() {
        let Some(at) = line.find("\"timestamp\":\"") else {
            if line.contains("\"type\":\"custom-title\"") {
                s.title = serde_json::from_str::<Value>(line).ok().and_then(|v| v["customTitle"].as_str().map(str::to_owned));
            }
            continue;
        };
        let Some(utc) = parse_utc(&line[at + 13..]) else { continue };
        let local = utc + offset;
        if local.div_euclid(86_400) != day {
            continue;
        }
        s.times.push(local);
        if s.cwd.is_empty() || line.contains("\"type\":\"user\"") || line.contains("\"type\":\"custom-title\"") {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if s.cwd.is_empty() {
                s.cwd = v["cwd"].as_str().unwrap_or_default().to_owned();
            }
            if v["type"] == "custom-title" {
                s.title = v["customTitle"].as_str().map(str::to_owned);
            }
            if v["type"] == "user" && v["isSidechain"].as_bool() != Some(true) {
                if let Some(text) = user_text(&v) {
                    s.prompts.push((local, one_line(&text, 220)));
                }
            }
        }
    }
    (!s.times.is_empty() && !s.cwd.is_empty()).then_some(s)
}

pub(crate) fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).creation_flags(CREATE_NO_WINDOW).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn folder_name(cwd: &str) -> String {
    Path::new(cwd).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| cwd.to_owned())
}

/// Commits of the day as (repo, "HH:MM mensagem"): local repos of the sessions plus everything GitHub indexed.
fn commits(date: &str, day: i64, cwds: &[String]) -> BTreeMap<String, Vec<String>> {
    let mut by_repo: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for cwd in cwds {
        let since = format!("--since={date} 00:00");
        let until = format!("--until={date} 23:59:59");
        let Some(log) = run("git", &["-C", cwd, "log", "--all", &since, &until, "--date=format:%H:%M", "--format=%ad %s"]) else { continue };
        by_repo.entry(folder_name(cwd)).or_default().extend(log.lines().map(str::to_owned));
    }
    // GitHub filters by UTC date; widen a day each side and keep only this local date.
    let ymd = |d: i64| {
        let (y, m, dd) = civil(d);
        format!("{y:04}-{m:02}-{dd:02}")
    };
    let range = format!("--author-date={}..{}", ymd(day - 1), ymd(day + 1));
    if let Some(out) = run("gh", &["search", "commits", "--author=@me", &range, "--json", "repository,commit", "--limit", "100"]) {
        for c in serde_json::from_str::<Value>(&out).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default() {
            let repo = c["repository"]["name"].as_str().unwrap_or("?").to_owned();
            let stamp = c["commit"]["author"]["date"].as_str().unwrap_or("");
            let msg = c["commit"]["message"].as_str().unwrap_or("").lines().next().unwrap_or("");
            if !stamp.starts_with(date) || by_repo.values().flatten().any(|l| l.ends_with(msg)) {
                continue;
            }
            by_repo.entry(repo).or_default().push(format!("{} {msg}", stamp.get(11..16).unwrap_or("")));
        }
    }
    by_repo.retain(|_, v| !v.is_empty());
    by_repo.values_mut().for_each(|v| v.sort());
    by_repo
}

fn work_log(date: &str) -> Result<String, String> {
    let offset = offset_secs();
    let day = local_day(date).ok_or("Data inválida; use AAAA-MM-DD")?;
    let day_start_utc = (day * 86_400 - offset - 86_400).max(0) as u64;
    let root = projects_dir().ok_or("Pasta do Claude Code não encontrada")?;
    let mut sessions = Vec::new();
    for project in std::fs::read_dir(&root).map_err(|e| e.to_string())?.flatten() {
        for file in std::fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let path = file.path();
            let fresh = file.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).is_some_and(|d| d.as_secs() >= day_start_utc);
            if fresh && path.extension().is_some_and(|e| e == "jsonl") {
                sessions.extend(session(&path, day, offset));
            }
        }
    }
    sessions.sort_by_key(|s| s.times.iter().min().copied());

    let mut out = format!("Atividade de {date} (horário local, UTC{}).\n", utc_offset());
    for s in &sessions {
        let spans = blocks(s.times.clone());
        let minutes: i64 = spans.iter().map(|(a, b)| (b - a) / 60).sum();
        out += &format!(
            "\n## Sessão do Claude Code: {} — {}\nPasta: {}\nAtiva: {} (≈{}h{:02})\n",
            folder_name(&s.cwd),
            s.title.as_deref().unwrap_or("(sem título)"),
            s.cwd,
            spans.iter().map(|(a, b)| format!("{}–{}", hhmm(*a), hhmm(*b))).collect::<Vec<_>>().join(", "),
            minutes / 60,
            minutes % 60,
        );
        let skip = s.prompts.len().saturating_sub(MAX_PROMPTS);
        for (t, p) in s.prompts.iter().skip(skip) {
            out += &format!("- {} {p}\n", hhmm(*t));
        }
    }
    if sessions.is_empty() {
        out += "\nNenhuma sessão do Claude Code neste dia.\n";
    }

    let mut cwds: Vec<String> = sessions.iter().map(|s| s.cwd.clone()).collect();
    cwds.dedup();
    let commits = commits(date, day, &cwds);
    out += "\n## Commits do dia\n";
    if commits.is_empty() {
        out += "Nenhum commit encontrado.\n";
    }
    for (repo, list) in commits {
        out += &format!("{repo}:\n{}\n", list.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"));
    }

    let pattern = crate::obsidian::vault()
        .ok()
        .and_then(|v| std::fs::read_to_string(v.join(crate::obsidian::MEMORY_DIR).join(PATTERN_NOTE)).ok());
    out += &match pattern {
        Some(p) => format!("\n## Padrão dos apontamentos (nota {PATTERN_NOTE})\n{p}"),
        None => "\nSem nota de padrão dos apontamentos na memória; pergunte o formato ao usuário.\n".into(),
    };
    Ok(out)
}

pub(crate) fn today() -> String {
    let local = now_unix() as i64 + offset_secs();
    let (y, m, d) = civil(local.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

pub const TOOLS: &[Tool] = &[Tool {
    name: "work_log",
    description: "Levanta o que o usuário trabalhou num dia para montar os apontamentos de horas: sessões do Claude Code (pasta, horários ativos e pedidos feitos), commits locais e do GitHub, e o padrão dos apontamentos dele. Use quando pedirem os apontamentos do dia; gere o texto exatamente no padrão devolvido.",
    schema: || json!({
        "type": "object",
        "properties": { "date": { "type": "string", "description": "AAAA-MM-DD; padrão hoje" } },
        "additionalProperties": false,
    }),
    level: |_| Level::Safe,
    describe: |i| format!("Levantando o trabalho de {}", i["date"].as_str().unwrap_or("hoje")),
    run: |input| work_log(&opt(input, "date").map(str::to_owned).unwrap_or_else(today)),
}];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip_and_timestamps() {
        assert_eq!(days_from_civil(2026, 11, 16), 20_773);
        assert_eq!(civil(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(parse_utc("2026-11-16T12:00:00.123Z"), Some(1_794_830_400));
    }

    #[test]
    fn activity_blocks_split_on_gaps_and_round_to_five_minutes() {
        let t = |h: i64, m: i64| h * 3600 + m * 60;
        let spans = blocks(vec![t(9, 2), t(9, 20), t(9, 47), t(11, 0), t(11, 31)]);
        assert_eq!(spans, vec![(t(9, 0), t(9, 50)), (t(11, 0), t(11, 0)), (t(11, 30), t(11, 35))]);
        assert_eq!(hhmm(t(13, 5)), "13:05");
    }

    #[test]
    fn user_text_drops_reminders_and_tool_results() {
        let v = json!({"message": {"content": "<system-reminder>x</system-reminder>\narruma o rateio"}});
        assert_eq!(user_text(&v).as_deref(), Some("arruma o rateio"));
        let tool = json!({"message": {"content": [{"type": "tool_result", "content": "ok"}]}});
        assert_eq!(user_text(&tool), None);
    }
}
