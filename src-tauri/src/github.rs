//! Monthly GitHub activity for the Commits tab, through the `gh` CLI. Uses the search API: the
//! contribution calendar lags hours behind a push.

use serde::Serialize;
use std::collections::HashSet;

use crate::worklog::run;

#[derive(Serialize)]
pub struct Month {
    /// Commits per day, index 0 = day 1.
    days: Vec<u32>,
    commits: u32,
    prs: u32,
    reviews: u32,
    issues: u32,
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn search_count(q: &str) -> u32 {
    run("gh", &["api", "-X", "GET", "search/issues", "-f", &format!("q={q}"), "--jq", ".total_count"])
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

/// Commit days from `sha date` lines, counting each commit once even when it is in several repos.
fn bucket(lines: &str, len: usize) -> Vec<u32> {
    let mut seen = HashSet::new();
    let mut days = vec![0; len];
    for (sha, date) in lines.lines().filter_map(|l| l.split_once(' ')) {
        let day: usize = date.get(8..10).and_then(|d| d.parse().ok()).unwrap_or(0);
        if (1..=len).contains(&day) && seen.insert(sha) {
            days[day - 1] += 1;
        }
    }
    days
}

/// `month` is `AAAA-MM`.
#[tauri::command(async)]
pub fn github_month(month: String) -> Result<Month, String> {
    let (year, m) = month.split_once('-').and_then(|(y, m)| Some((y.parse::<i32>().ok()?, m.parse::<u32>().ok()?))).ok_or("mês inválido")?;
    let len = days_in_month(year, m);
    let range = format!("{month}-01..{month}-{len:02}");
    let lines = run("gh", &[
        "api", "-X", "GET", "search/commits", "-f", &format!("q=author:@me author-date:{range}"), "-f", "per_page=100", "--paginate",
        "--jq", ".items[] | .sha + \" \" + .commit.author.date",
    ])
    .ok_or("Não consegui falar com o GitHub; confira o `gh auth status`")?;
    let days = bucket(&lines, len as usize);
    Ok(Month {
        commits: days.iter().sum(),
        days,
        prs: search_count(&format!("author:@me type:pr created:{range}")),
        reviews: search_count(&format!("reviewed-by:@me type:pr updated:{range}")),
        issues: search_count(&format!("author:@me type:issue created:{range}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_by_day_once_per_sha() {
        let lines = "a 2026-11-03T10:00:00-03:00\nb 2026-11-03T11:00:00-03:00\na 2026-11-03T10:00:00-03:00\nc 2026-11-30T09:00:00-03:00\n";
        let days = bucket(lines, 30);
        assert_eq!((days[2], days[29], days.iter().sum::<u32>()), (2, 1, 3));
        assert_eq!(days_in_month(2028, 2), 29);
    }
}
