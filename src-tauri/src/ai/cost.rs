//! Official spend of the Anthropic organization, from the Usage and Cost Analytics API.
//! Needs an Admin API key (`sk-ant-admin…`); the regular key is rejected there.

use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::secrets;

const COST_URL: &str = "https://api.anthropic.com/v1/organizations/analytics/cost";
const API_VERSION: &str = "2026-10-21";
const BETA: &str = "analytics-usage-cost-2026-08-24";
pub const ADMIN_KEY: &str = "anthropic_admin_key";

#[derive(serde::Serialize)]
pub struct Cost {
    since: String,
    total_usd: f64,
    by_model: Vec<(String, f64)>,
    refreshed_at: Option<String>,
}

fn month_start_utc() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (year, month, _) = crate::google::civil(secs as i64 / 86_400);
    format!("{year:04}-{month:02}-01T00:00:00Z")
}

/// Amounts come as decimal strings in cents.
fn usd(row: &Value) -> f64 {
    row["cost"]["amount"].as_str().and_then(|a| a.parse::<f64>().ok()).unwrap_or(0.0) / 100.0
}

/// Spend of the current calendar month (UTC) up to the last complete hour, by model.
#[tauri::command(async)]
pub async fn api_cost() -> Result<Cost, String> {
    let key = secrets::get(ADMIN_KEY).ok_or("Cadastre a chave de Admin da Anthropic")?;
    let since = month_start_utc();
    let http = reqwest::Client::new();
    let mut by_model: Vec<(String, f64)> = Vec::new();
    let mut refreshed_at = None;
    let mut page: Option<String> = None;
    loop {
        let mut query = vec![("starting_at", since.clone()), ("group_by[]", "model".into()), ("limit", "100".into())];
        if let Some(p) = &page {
            query.push(("page", p.clone()));
        }
        let response = http
            .get(COST_URL)
            .header("x-api-key", &key)
            .header("anthropic-version", API_VERSION)
            .header("anthropic-beta", BETA)
            .query(&query)
            .send()
            .await
            .map_err(|e| format!("Sem conexão com a API: {e}"))?;
        let status = response.status();
        let body: Value = response.json().await.map_err(|e| e.to_string())?;
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err("A chave precisa ser uma Admin API key (sk-ant-admin…) de uma organização no Console".into());
        }
        if !status.is_success() {
            return Err(body["error"]["message"].as_str().unwrap_or("Erro na API de custo").to_owned());
        }
        for row in body["data"].as_array().into_iter().flatten() {
            let model = row["group"]["model"].as_str().unwrap_or("outros").to_owned();
            match by_model.iter_mut().find(|(m, _)| *m == model) {
                Some((_, total)) => *total += usd(row),
                None => by_model.push((model, usd(row))),
            }
        }
        refreshed_at = body["data_refreshed_at"].as_str().map(str::to_owned).or(refreshed_at);
        match body["next_page"].as_str() {
            Some(next) if body["has_more"].as_bool() == Some(true) => page = Some(next.to_owned()),
            _ => break,
        }
    }
    by_model.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(Cost { since, total_usd: by_model.iter().map(|(_, v)| v).sum(), by_model, refreshed_at })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amount_in_cents_to_dollars() {
        let row = serde_json::json!({"cost": {"amount": "41280.000000"}});
        assert_eq!(usd(&row), 412.8);
    }
}
