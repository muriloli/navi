//! OAuth for installed apps: loopback redirect + PKCE, shared by the Google and Spotify sign-ins.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

pub(crate) fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(crate) fn query_param(target: &str, key: &str) -> Option<String> {
    let query = target.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Waits for the provider's redirect on the loopback listener and answers the browser tab.
pub(crate) fn wait_for_code(listener: TcpListener, state: &str, provider: &str, timeout: Duration) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let target = request.split_whitespace().nth(1).unwrap_or("");
                if !target.contains("code=") && !target.contains("error=") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    continue;
                }
                let ok = query_param(target, "state").as_deref() == Some(state) && query_param(target, "code").is_some();
                let page = if ok { "Conta conectada. Pode fechar esta aba e voltar para a Navi." } else { "Não deu certo. Volte para a Navi e tente de novo." };
                let body = format!("<!doctype html><meta charset=utf-8><body style=\"font:16px system-ui;padding:40px\">{page}</body>");
                let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
                if let Some(error) = query_param(target, "error") {
                    return Err(format!("O {provider} recusou o login: {error}"));
                }
                if !ok {
                    return Err(format!("Resposta do {provider} inválida (state diferente)"));
                }
                return Ok(query_param(target, "code").unwrap_or_default());
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() > timeout {
                    return Err(format!("O login no {provider} não foi concluído a tempo"));
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// S256 code challenge for a PKCE verifier.
pub(crate) fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_query_parsing() {
        let target = "/?state=abc&code=4%2F0Ab_x&scope=email+openid";
        assert_eq!(query_param(target, "code").as_deref(), Some("4/0Ab_x"));
        assert_eq!(query_param(target, "scope").as_deref(), Some("email openid"));
        assert_eq!(query_param(target, "missing"), None);
    }
}
