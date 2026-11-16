//! Long-term memory as plain Markdown in the user's Obsidian vault. Reads and searches cover
//! the whole vault; writes are confined to `IA/Memória/`.

use std::fs;
use std::path::{Component, Path, PathBuf};

pub const MEMORY_DIR: &str = "IA/Memória";
const PROFILE: &str = "IA/Memória/Perfil.md";
const MAX_READ_CHARS: usize = 20_000;
const MAX_PROFILE_CHARS: usize = 6_000;
const MAX_HITS: usize = 25;
const MAX_LISTED: usize = 200;

pub fn vault() -> Result<PathBuf, String> {
    let settings = crate::settings::read();
    let path = crate::settings::get_str(&settings, "vaultPath")
        .ok_or("O cofre do Obsidian não está configurado (Configurações → IA).")?;
    let path = PathBuf::from(path);
    if !path.is_dir() {
        return Err(format!("A pasta do cofre não existe: {}", path.display()));
    }
    Ok(path)
}

/// Resolves a vault-relative note path, refusing anything that could escape the vault.
fn resolve(vault: &Path, rel: &str) -> Result<PathBuf, String> {
    let mut rel = rel.trim().replace('\\', "/").trim_start_matches('/').to_owned();
    if !rel.to_lowercase().ends_with(".md") {
        rel.push_str(".md");
    }
    let rel_path = Path::new(&rel);
    if rel_path.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("Caminho inválido: {rel}"));
    }
    let full = vault.join(rel_path);
    // Symlinks/junctions inside the vault could still point outside it.
    if let (Ok(real), Ok(root)) = (full.canonicalize(), vault.canonicalize()) {
        if !real.starts_with(&root) {
            return Err(format!("Caminho fora do cofre: {rel}"));
        }
    }
    Ok(full)
}

/// Note paths for `memory_write` are relative to `IA/Memória/`; a full vault path is accepted too.
fn memory_path(rel: &str) -> String {
    let rel = rel.trim().replace('\\', "/");
    let rel = rel.trim_start_matches('/');
    match rel.strip_prefix(MEMORY_DIR) {
        Some(rest) => format!("{MEMORY_DIR}/{}", rest.trim_start_matches('/')),
        None => format!("{MEMORY_DIR}/{rel}"),
    }
}

fn notes(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            notes(&path, out);
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")) {
            out.push(path);
        }
    }
}

fn relative(vault: &Path, path: &Path) -> String {
    path.strip_prefix(vault).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}\n… (cortado)", &text[..i]),
        None => text.to_owned(),
    }
}

/// Targets of `[[link]]`, `[[link|alias]]` and `[[link#heading]]`.
fn outlinks(text: &str) -> Vec<String> {
    let mut links = Vec::new();
    for part in text.split("[[").skip(1) {
        if let Some(end) = part.find("]]") {
            let target = part[..end].split(['|', '#']).next().unwrap_or_default().trim();
            if !target.is_empty() && !links.iter().any(|l| l == target) {
                links.push(target.to_owned());
            }
        }
    }
    links
}

fn links_to(text: &str, stem: &str) -> bool {
    outlinks(text).iter().any(|l| {
        let name = l.rsplit('/').next().unwrap_or(l);
        name.trim_end_matches(".md").eq_ignore_ascii_case(stem)
    })
}

pub fn ensure_structure(vault: &Path) {
    let memory = vault.join(MEMORY_DIR);
    let _ = fs::create_dir_all(memory.join("Projetos"));
    let _ = fs::create_dir_all(memory.join("Diário"));
    let profile = vault.join(PROFILE);
    if !profile.exists() {
        let _ = fs::write(profile, "# Perfil\n\n");
    }
}

pub fn profile(vault: &Path) -> String {
    let text = fs::read_to_string(vault.join(PROFILE)).unwrap_or_default();
    truncate(text.trim(), MAX_PROFILE_CHARS)
}

pub fn search(query: &str) -> Result<String, String> {
    search_in(&vault()?, query)
}

fn search_in(vault: &Path, query: &str) -> Result<String, String> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Err("Busca vazia.".into());
    }
    let mut files = Vec::new();
    notes(vault, &mut files);
    let mut out = Vec::new();
    let mut hits = 0;
    for file in files {
        let name_hit = file.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase().contains(&needle));
        let Ok(text) = fs::read_to_string(&file) else { continue };
        let lines: Vec<String> = text
            .lines()
            .enumerate()
            .filter(|(_, l)| l.to_lowercase().contains(&needle))
            .take(3)
            .map(|(i, l)| format!("  L{}: {}", i + 1, truncate(l.trim(), 160)))
            .collect();
        if name_hit || !lines.is_empty() {
            out.push(relative(vault, &file));
            out.extend(lines);
            hits += 1;
            if hits >= MAX_HITS {
                out.push("… (mais resultados omitidos; refine a busca)".into());
                break;
            }
        }
    }
    Ok(if out.is_empty() { format!("Nada encontrado para \"{query}\".") } else { out.join("\n") })
}

pub fn read(rel: &str) -> Result<String, String> {
    read_in(&vault()?, rel)
}

fn read_in(vault: &Path, rel: &str) -> Result<String, String> {
    let path = resolve(vault, rel)?;
    let text = fs::read_to_string(&path).map_err(|_| format!("Nota não encontrada: {rel}"))?;
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();

    let mut files = Vec::new();
    notes(vault, &mut files);
    let backlinks: Vec<String> = files
        .iter()
        .filter(|f| **f != path)
        .filter(|f| fs::read_to_string(f).is_ok_and(|t| links_to(&t, &stem)))
        .map(|f| relative(vault, f))
        .collect();

    let links = outlinks(&text).iter().map(|l| format!("[[{l}]]")).collect::<Vec<_>>().join(", ");
    Ok(format!(
        "{}\n\n---\nLinks: {}\nBacklinks: {}",
        truncate(&text, MAX_READ_CHARS),
        if links.is_empty() { "nenhum".into() } else { links },
        if backlinks.is_empty() { "nenhum".into() } else { backlinks.join(", ") },
    ))
}

pub fn list(folder: Option<&str>) -> Result<String, String> {
    let vault = vault()?;
    let folder = folder.unwrap_or(MEMORY_DIR).trim().replace('\\', "/");
    let dir = vault.join(folder.trim_matches('/'));
    if Path::new(&folder).components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
        return Err(format!("Pasta inválida: {folder}"));
    }
    let mut files = Vec::new();
    notes(&dir, &mut files);
    files.sort();
    let mut lines: Vec<String> = files.iter().take(MAX_LISTED).map(|f| relative(&vault, f)).collect();
    if files.len() > MAX_LISTED {
        lines.push(format!("… e mais {}", files.len() - MAX_LISTED));
    }
    Ok(if lines.is_empty() { format!("Nenhuma nota em {folder}.") } else { lines.join("\n") })
}

/// True when writing would replace an existing note (the sensitive case).
pub fn would_overwrite(rel: &str, mode: &str) -> bool {
    mode == "overwrite"
        && vault().and_then(|v| resolve(&v, &memory_path(rel))).is_ok_and(|p| p.exists())
}

pub fn write(rel: &str, content: &str, mode: &str) -> Result<String, String> {
    write_in(&vault()?, rel, content, mode)
}

fn write_in(vault: &Path, rel: &str, content: &str, mode: &str) -> Result<String, String> {
    let path = resolve(vault, &memory_path(rel))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let existing = fs::read_to_string(&path).ok();
    let text = match (mode, &existing) {
        ("append", Some(old)) if !old.is_empty() => {
            let sep = if old.ends_with('\n') { "" } else { "\n" };
            format!("{old}{sep}{}\n", content.trim_end())
        }
        _ => format!("{}\n", content.trim_end()),
    };
    fs::write(&path, text).map_err(|e| e.to_string())?;
    let verb = match (mode, existing.is_some()) {
        (_, false) => "Criada",
        ("append", true) => "Atualizada",
        _ => "Substituída",
    };
    Ok(format!("{verb}: {}", relative(vault, &path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_links() {
        assert_eq!(outlinks("ver [[Ilha]] e [[Projetos/Ilha|a ilha]] e [[Perfil#Gostos]]"), ["Ilha", "Projetos/Ilha", "Perfil"]);
        assert!(links_to("sobre [[Projetos/Ilha|x]]", "ilha"));
        assert!(!links_to("sobre [[Ilhabela]]", "Ilha"));
    }

    #[test]
    fn writes_reads_and_searches() {
        let vault = std::env::temp_dir().join(format!("ilha-vault-{}", std::process::id()));
        let _ = fs::remove_dir_all(&vault);
        ensure_structure(&vault);
        assert!(vault.join("IA/Memória/Diário").is_dir());

        assert_eq!(write_in(&vault, "Projetos/Ilha", "# Ilha
Dynamic Island #projeto", "append").unwrap(), "Criada: IA/Memória/Projetos/Ilha.md");
        write_in(&vault, "Diário/2026-11-15", "- Trabalhei na [[Projetos/Ilha]]", "append").unwrap();
        write_in(&vault, "Diário/2026-11-15", "- Fase 2", "append").unwrap();
        assert_eq!(fs::read_to_string(vault.join("IA/Memória/Diário/2026-11-15.md")).unwrap(), "- Trabalhei na [[Projetos/Ilha]]
- Fase 2
");
        assert!(write_in(&vault, "../../fora", "x", "append").is_err());

        let note = read_in(&vault, "IA/Memória/Projetos/Ilha").unwrap();
        assert!(note.contains("Backlinks: IA/Memória/Diário/2026-11-15.md"), "{note}");
        let hits = search_in(&vault, "#PROJETO").unwrap();
        assert!(hits.starts_with("IA/Memória/Projetos/Ilha.md
  L2:"), "{hits}");

        write_in(&vault, "Projetos/Ilha", "nova", "overwrite").unwrap();
        assert_eq!(fs::read_to_string(vault.join("IA/Memória/Projetos/Ilha.md")).unwrap(), "nova
");
        let _ = fs::remove_dir_all(&vault);
    }

    #[test]
    fn confines_paths() {
        let vault = std::env::temp_dir();
        assert!(resolve(&vault, "../fora").is_err());
        assert!(resolve(&vault, "C:/Windows/x").is_err());
        assert!(resolve(&vault, "IA/Memória/Perfil").unwrap().ends_with("IA/Memória/Perfil.md"));
        assert_eq!(memory_path("Projetos/Ilha"), "IA/Memória/Projetos/Ilha");
        assert_eq!(memory_path("IA/Memória/Perfil.md"), "IA/Memória/Perfil.md");
        assert_eq!(memory_path("/IA/Memória/Diário/2026-11-15"), "IA/Memória/Diário/2026-11-15");
    }
}
