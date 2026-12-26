//! `polyenv init`: monta o polyenv.toml a partir dos manifestos do projeto.

use crate::adapter::adapter;
use crate::config::{self, CONFIG_FILE, Config, Lang, LangConfig};
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::Path;

/// Versões usadas quando o projeto não diz qual quer.
const DEFAULT_PYTHON: &str = "3.13";
const DEFAULT_NODE: &str = "24";
const DEFAULT_RUST: &str = "1.100";

/// Arquivo do projeto que indica cada linguagem.
pub fn manifest(lang: Lang) -> &'static str {
    match lang {
        Lang::Python => "pyproject.toml",
        Lang::Node => "package.json",
        Lang::Go => "go.mod",
        Lang::Rust => "Cargo.toml",
    }
}

pub fn run(root: &Path) -> Result<()> {
    let path = root.join(CONFIG_FILE);
    if path.symlink_metadata().is_ok() {
        bail!(
            "{CONFIG_FILE} já existe em {}. Edite o arquivo ou apague-o antes de rodar init.",
            root.display()
        );
    }
    let (config, warnings) = detect(root)?;
    let text = if config.is_empty() {
        println!("Nenhum pyproject.toml, package.json, go.mod ou Cargo.toml encontrado: criei um exemplo comentado.");
        format!(
            "# Descomente as linguagens do projeto e rode `polyenv sync`.\n\
             # [python]\n# version = \"{DEFAULT_PYTHON}\"\n# [python.dependencies]\n# requests = \">=2.32\"\n\n\
             # [node]\n# version = \"{DEFAULT_NODE}\"\n# [node.dependencies]\n# left-pad = \"^1.3.0\"\n"
        )
    } else {
        toml::to_string(&config)?
    };
    config::write_atomic(&path, &text)?;
    println!("Criado {}", path.display());
    for (lang, lc) in &config {
        println!(
            "  {} {}: {} dependência(s)",
            lang.name(),
            lc.version,
            lc.dependencies.len()
        );
    }
    for w in warnings {
        eprintln!("aviso: {w}");
    }
    println!("Confira o arquivo e rode `polyenv sync`.");
    Ok(())
}

/// Lê os manifestos do projeto. O que não dá para representar vira aviso, nunca some calado.
pub fn detect(root: &Path) -> Result<(Config, Vec<String>)> {
    let mut config = Config::new();
    let mut warnings = Vec::new();
    if let Some(text) = read_opt(&root.join("pyproject.toml"))? {
        let doc: toml::Table = toml::from_str(&text).context("pyproject.toml inválido. Corrija-o antes do init")?;
        config.insert(Lang::Python, from_pyproject(&doc, &mut warnings));
    }
    if let Some(text) = read_opt(&root.join("package.json"))? {
        let doc: serde_json::Value =
            serde_json::from_str(&text).context("package.json inválido. Corrija-o antes do init")?;
        config.insert(Lang::Node, from_package_json(&doc, &mut warnings));
    }
    if let Some(text) = read_opt(&root.join("go.mod"))? {
        let line = text.lines().find_map(|l| l.trim().strip_prefix("go "));
        let version = line
            .and_then(first_version)
            .context("go.mod sem a linha `go <versão>`. Inclua-a antes do init")?;
        config.insert(
            Lang::Go,
            LangConfig {
                version,
                ..Default::default()
            },
        );
    }
    if let Some(text) = read_opt(&root.join("Cargo.toml"))? {
        let doc: toml::Table = toml::from_str(&text).context("Cargo.toml inválido. Corrija-o antes do init")?;
        let version = doc
            .get("package")
            .and_then(|p| p.get("rust-version"))
            .and_then(|v| v.as_str())
            .and_then(first_version);
        let version = version.unwrap_or_else(|| DEFAULT_RUST.into());
        config.insert(
            Lang::Rust,
            LangConfig {
                version,
                ..Default::default()
            },
        );
    }
    Ok((config, warnings))
}

fn read_opt(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("não consegui ler {}", path.display())),
    }
}

fn from_pyproject(doc: &toml::Table, warnings: &mut Vec<String>) -> LangConfig {
    let project = doc.get("project").and_then(|p| p.as_table());
    let get = |k| project.and_then(|p| p.get(k));
    let mut lc = LangConfig {
        version: get("requires-python")
            .and_then(|v| v.as_str())
            .and_then(first_version)
            .unwrap_or_else(|| DEFAULT_PYTHON.into()),
        ..Default::default()
    };
    for item in get("dependencies").and_then(|d| d.as_array()).into_iter().flatten() {
        let text = item.as_str().unwrap_or_default();
        match config::split_requirement(Lang::Python, text) {
            Ok((name, spec)) => {
                lc.dependencies.insert(name, spec);
            }
            Err(e) => warnings.push(format!("dependência Python não importada ({text}): {e}")),
        }
    }
    let poetry = doc
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("dependencies"));
    if poetry.is_some() {
        warnings.push("[tool.poetry.dependencies] não é importado. Copie as dependências à mão.".into());
    }
    if get("optional-dependencies").is_some() || doc.contains_key("dependency-groups") {
        warnings.push("dependências opcionais e grupos do pyproject.toml não foram importados.".into());
    }
    lc
}

fn from_package_json(doc: &serde_json::Value, warnings: &mut Vec<String>) -> LangConfig {
    let mut lc = LangConfig {
        version: doc["engines"]["node"]
            .as_str()
            .and_then(first_version)
            .unwrap_or_else(|| DEFAULT_NODE.into()),
        ..Default::default()
    };
    for key in ["devDependencies", "dependencies"] {
        for (name, spec) in doc[key].as_object().into_iter().flatten() {
            let spec = spec.as_str().unwrap_or_default();
            match adapter(Lang::Node).check_dep(name, spec) {
                Ok(()) => {
                    lc.dependencies.insert(name.clone(), spec.to_string());
                }
                Err(e) => warnings.push(format!("dependência Node não importada ({name}): {e}")),
            }
        }
    }
    if doc.get("optionalDependencies").is_some() || doc.get("workspaces").is_some() {
        warnings.push("optionalDependencies e workspaces do package.json não foram importados.".into());
    }
    lc
}

/// Primeiro número de uma faixa: ">=3.11,<4" vira "3.11".
fn first_version(range: &str) -> Option<String> {
    let start = range.find(|c: char| c.is_ascii_digit())?;
    let v: String = range[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let v = v.trim_end_matches('.').to_string();
    config::valid_version(&v).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecta_manifestos_e_avisa_o_que_ficou_de_fora() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("pyproject.toml"),
            "[project]\nname='x'\nrequires-python='>=3.11,<4'\ndependencies=['requests>=2','rich','y @ https://m/y.whl', \"z>=1; python_version<'3.12'\"]\n",
        )
        .unwrap();
        fs::write(
            d.path().join("package.json"),
            r#"{"engines":{"node":"^20.1.0"},"dependencies":{"a":"^1","b":"file:../b"},"devDependencies":{"c":"~2.0"}}"#,
        )
        .unwrap();
        let (c, w) = detect(d.path()).unwrap();
        assert_eq!(c[&Lang::Python].version, "3.11");
        assert_eq!(c[&Lang::Python].dependencies.len(), 3);
        assert_eq!(c[&Lang::Python].dependencies["rich"], "*");
        assert_eq!(c[&Lang::Node].version, "20.1.0");
        assert_eq!(c[&Lang::Node].dependencies.keys().collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(w.len(), 2, "{w:?}");
        fs::write(d.path().join("go.mod"), "module x\n\ngo 1.24.5\n").unwrap();
        fs::write(
            d.path().join("Cargo.toml"),
            "[package]\nname='x'\nrust-version='1.90'\n",
        )
        .unwrap();
        let (c, _) = detect(d.path()).unwrap();
        assert_eq!(
            (c[&Lang::Go].version.as_str(), c[&Lang::Rust].version.as_str()),
            ("1.24.5", "1.90")
        );
        // O que o init gera precisa ser aceito pela própria validação.
        assert_eq!(config::parse(&toml::to_string(&c).unwrap()).unwrap(), c);
    }
}
