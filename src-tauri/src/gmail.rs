//! Read-only Gmail for the connected Google accounts: search and read for the AI, and new-mail
//! polling for the island.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::ai::tools::{arg, opt, Level, Tool};
use crate::google::{access_token, account_for, accounts, block_on};

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const INBOX_QUERY: &str = "in:inbox is:unread newer_than:1d -category:promotions -category:social";
const MAX_RESULTS: u64 = 20;
const MAX_BODY: usize = 8000;

/// Unread ids already seen per account; an account's first poll only fills it, so old mail doesn't pop up.
static SEEN: Mutex<Option<HashMap<String, HashSet<String>>>> = Mutex::new(None);

#[derive(serde::Serialize)]
pub struct Mail {
    id: String,
    account: String,
    from: String,
    from_email: String,
    subject: String,
    snippet: String,
    date: String,
}

async fn get(email: &str, path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
    let token = access_token(email).await?;
    let response = reqwest::Client::new()
        .get(format!("{API}/{path}"))
        .bearer_auth(token)
        .query(query)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if status.as_u16() == 403 {
        return Err(format!("{email}: sem acesso ao Gmail. Ative a Gmail API no Google Cloud e conecte a conta de novo nas Configurações"));
    }
    if !status.is_success() {
        return Err(format!("{email}: {}", body["error"]["message"].as_str().unwrap_or("erro no Gmail")));
    }
    Ok(body)
}

async fn ids(email: &str, query: &str, max: u64) -> Result<Vec<String>, String> {
    let body = get(email, "messages", &[("q", query), ("maxResults", &max.to_string())]).await?;
    Ok(body["messages"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_owned)).collect())
}

fn header<'a>(message: &'a Value, name: &str) -> &'a str {
    message["payload"]["headers"]
        .as_array()
        .and_then(|h| h.iter().find(|h| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))))
        .and_then(|h| h["value"].as_str())
        .unwrap_or("")
}

/// `"Ana Souza" <ana@x.com>` → ("Ana Souza", "ana@x.com"); a bare address is both.
fn split_from(from: &str) -> (String, String) {
    match from.rsplit_once('<') {
        Some((name, addr)) => {
            let addr = addr.trim_end_matches('>').trim().to_lowercase();
            let name = name.trim().trim_matches('"').trim();
            (if name.is_empty() { addr.clone() } else { name.to_owned() }, addr)
        }
        None => (from.trim().to_owned(), from.trim().to_lowercase()),
    }
}

async fn mail(email: &str, id: &str) -> Result<Mail, String> {
    let m = get(email, &format!("messages/{id}"), &[("format", "metadata"), ("metadataHeaders", "From"), ("metadataHeaders", "Subject"), ("metadataHeaders", "Date")]).await?;
    let (from, from_email) = split_from(header(&m, "From"));
    Ok(Mail {
        id: id.to_owned(),
        account: email.to_owned(),
        from,
        from_email,
        subject: header(&m, "Subject").to_owned(),
        snippet: m["snippet"].as_str().unwrap_or("").to_owned(),
        date: header(&m, "Date").to_owned(),
    })
}

/// Unread inbox mail that arrived since the last call, across all connected accounts.
#[tauri::command(async)]
pub async fn gmail_new() -> Result<Vec<Mail>, String> {
    let mut out = Vec::new();
    for email in accounts() {
        let current = ids(&email, INBOX_QUERY, MAX_RESULTS).await?;
        let fresh: Vec<String> = {
            let mut seen = SEEN.lock().unwrap();
            let seen = seen.get_or_insert_with(HashMap::new);
            let first = !seen.contains_key(&email);
            let known = seen.entry(email.clone()).or_default();
            let fresh = current.iter().filter(|id| !first && !known.contains(*id)).cloned().collect();
            known.extend(current);
            fresh
        };
        for id in fresh {
            out.push(mail(&email, &id).await?);
        }
    }
    Ok(out)
}

fn decode(data: &str) -> String {
    URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// First part of the given MIME type, depth-first.
fn part<'a>(payload: &'a Value, mime: &str) -> Option<&'a Value> {
    if payload["mimeType"].as_str() == Some(mime) && payload["body"]["data"].is_string() {
        return Some(payload);
    }
    payload["parts"].as_array()?.iter().find_map(|p| part(p, mime))
}

// ponytail: crude tag stripper, enough for the AI to read an HTML-only mail; use an HTML parser if layout matters.
fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn body_text(payload: &Value) -> String {
    if let Some(p) = part(payload, "text/plain") {
        return decode(p["body"]["data"].as_str().unwrap_or(""));
    }
    part(payload, "text/html").map(|p| strip_html(&decode(p["body"]["data"].as_str().unwrap_or("")))).unwrap_or_default()
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "gmail_search",
        description: "Busca e-mails no Gmail do usuário com a sintaxe de busca do Gmail (ex.: \"is:unread newer_than:1d\", \"from:fulano subject:boleto\"). Sem query, traz os não lidos da caixa de entrada do último dia. Devolve data, remetente, assunto, trecho e o id (para gmail_read).",
        schema: || json!({
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "max": { "type": "integer", "description": "Até 20; padrão 10" },
                "account": { "type": "string", "description": "E-mail da conta; omita para todas" },
            },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |_| "Lendo o Gmail".into(),
        run: |input| {
            let query = opt(input, "query").unwrap_or("in:inbox is:unread newer_than:1d");
            let max = input["max"].as_u64().unwrap_or(10).min(MAX_RESULTS);
            let targets = match opt(input, "account") {
                Some(_) => vec![account_for(input)?],
                None => accounts(),
            };
            if targets.is_empty() {
                return Err("Nenhuma conta Google conectada; conecte nas Configurações".into());
            }
            block_on(async {
                let mut lines = Vec::new();
                for email in &targets {
                    for id in ids(email, query, max).await? {
                        let m = mail(email, &id).await?;
                        lines.push(format!("{} · {} <{}> · {} — {} [id {} · {email}]", m.date, m.from, m.from_email, m.subject, m.snippet, m.id));
                    }
                }
                Ok(if lines.is_empty() { format!("Nenhum e-mail para \"{query}\".") } else { lines.join("\n") })
            })
        },
    },
    Tool {
        name: "gmail_read",
        description: "Lê o conteúdo de um e-mail pelo id que veio do gmail_search.",
        schema: || json!({
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "account": { "type": "string", "description": "E-mail da conta onde está a mensagem" },
            },
            "required": ["id"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |_| "Lendo um e-mail".into(),
        run: |input| {
            let email = account_for(input)?;
            let id = arg(input, "id")?;
            block_on(async {
                let m = get(&email, &format!("messages/{id}"), &[("format", "full")]).await?;
                let mut body = body_text(&m["payload"]);
                if body.len() > MAX_BODY {
                    body.truncate(body.floor_char_boundary(MAX_BODY));
                    body.push_str("\n[…cortado]");
                }
                Ok(format!(
                    "De: {}\nPara: {}\nData: {}\nAssunto: {}\n\n{body}",
                    header(&m, "From"),
                    header(&m, "To"),
                    header(&m, "Date"),
                    header(&m, "Subject"),
                ))
            })
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sender_parsing() {
        assert_eq!(split_from("\"Ana Souza\" <Ana@X.com>"), ("Ana Souza".into(), "ana@x.com".into()));
        assert_eq!(split_from("<no-reply@x.com>"), ("no-reply@x.com".into(), "no-reply@x.com".into()));
        assert_eq!(split_from("bob@x.com"), ("bob@x.com".into(), "bob@x.com".into()));
    }

    #[test]
    fn prefers_plain_text_and_strips_html() {
        let html = json!({"mimeType": "text/html", "body": {"data": URL_SAFE_NO_PAD.encode("<p>Oi&nbsp;<b>Murilo</b></p>")}});
        assert_eq!(body_text(&json!({"mimeType": "multipart/alternative", "parts": [html.clone()]})), "Oi Murilo");
        let plain = json!({"mimeType": "text/plain", "body": {"data": URL_SAFE_NO_PAD.encode("texto")}});
        assert_eq!(body_text(&json!({"mimeType": "multipart/alternative", "parts": [html, plain]})), "texto");
    }
}
