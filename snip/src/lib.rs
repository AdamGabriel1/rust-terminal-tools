//! Biblioteca de comandos salvos. Arquivo texto: `nome<TAB>comando`, uma linha por snippet.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Snippet {
    pub nome: String,
    pub comando: String,
}

#[derive(Debug, Default)]
pub struct Biblioteca {
    pub snippets: Vec<Snippet>,
    caminho: Option<PathBuf>,
}

impl Biblioteca {
    pub fn abrir(caminho: &Path) -> io::Result<Self> {
        let snippets = match fs::read_to_string(caminho) {
            Ok(c) => c.lines().filter_map(parse_linha).collect(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            snippets,
            caminho: Some(caminho.to_path_buf()),
        })
    }

    fn salvar(&self) -> io::Result<()> {
        if let Some(c) = &self.caminho {
            let texto: String = self
                .snippets
                .iter()
                .map(|s| format!("{}\t{}\n", s.nome, s.comando))
                .collect();
            fs::write(c, texto)?;
        }
        Ok(())
    }

    /// Adiciona ou substitui um snippet com o mesmo nome.
    pub fn adicionar(&mut self, nome: &str, comando: &str) -> Result<(), String> {
        let nome = nome.trim();
        let comando = comando.trim();
        if nome.is_empty() || comando.is_empty() {
            return Err("nome e comando são obrigatórios".into());
        }
        if nome.contains('\t') || nome.contains('\n') || comando.contains('\n') {
            return Err(
                "nome não pode ter tabulação e comando não pode ter quebra de linha".into(),
            );
        }
        self.snippets.retain(|s| s.nome != nome);
        self.snippets.push(Snippet {
            nome: nome.into(),
            comando: comando.into(),
        });
        self.snippets.sort_by(|a, b| a.nome.cmp(&b.nome));
        self.salvar().map_err(|e| e.to_string())
    }

    pub fn remover(&mut self, nome: &str) -> Result<(), String> {
        let antes = self.snippets.len();
        self.snippets.retain(|s| s.nome != nome);
        if self.snippets.len() == antes {
            return Err(format!("snippet não encontrado: {nome}"));
        }
        self.salvar().map_err(|e| e.to_string())
    }

    pub fn buscar(&self, termo: &str) -> Vec<&Snippet> {
        let t = termo.to_lowercase();
        self.snippets
            .iter()
            .filter(|s| s.nome.to_lowercase().contains(&t) || s.comando.to_lowercase().contains(&t))
            .collect()
    }

    pub fn obter(&self, nome: &str) -> Option<&Snippet> {
        self.snippets.iter().find(|s| s.nome == nome)
    }
}

/// Nomes de placeholders `{{nome}}` do comando, na ordem em que aparecem, sem repetir.
pub fn placeholders(comando: &str) -> Vec<String> {
    let mut nomes: Vec<String> = Vec::new();
    let mut resto = comando;
    while let Some(i) = resto.find("{{") {
        let depois = &resto[i + 2..];
        let Some(j) = depois.find("}}") else {
            break;
        };
        let nome = depois[..j].trim();
        if !nome.is_empty() && !nomes.iter().any(|n| n == nome) {
            nomes.push(nome.to_string());
        }
        resto = &depois[j + 2..];
    }
    nomes
}

/// Substitui cada `{{nome}}` pelo valor informado. Placeholders sem valor ficam como estão.
pub fn preencher(comando: &str, valores: &[(String, String)]) -> String {
    let mut saida = comando.to_string();
    for (nome, valor) in valores {
        saida = saida.replace(&format!("{{{{{nome}}}}}"), valor);
    }
    saida
}

fn parse_linha(linha: &str) -> Option<Snippet> {
    let (nome, comando) = linha.split_once('\t')?;
    if nome.is_empty() || comando.is_empty() {
        return None;
    }
    Some(Snippet {
        nome: nome.into(),
        comando: comando.into(),
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn temp(nome: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("snip-{}-{}", nome, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("snippets.tsv")
    }

    #[test]
    fn adiciona_busca_e_ordena() {
        let c = temp("a");
        let mut b = Biblioteca::abrir(&c).unwrap();
        b.adicionar("logs", "journalctl -f").unwrap();
        b.adicionar("disco", "df -h").unwrap();
        assert_eq!(b.snippets[0].nome, "disco");
        assert_eq!(b.buscar("journal").len(), 1);
        assert_eq!(b.buscar("LOGS").len(), 1);
    }

    #[test]
    fn substitui_mesmo_nome() {
        let c = temp("b");
        let mut b = Biblioteca::abrir(&c).unwrap();
        b.adicionar("x", "uno").unwrap();
        b.adicionar("x", "dos").unwrap();
        assert_eq!(b.snippets.len(), 1);
        assert_eq!(b.obter("x").unwrap().comando, "dos");
    }

    #[test]
    fn persiste_e_remove() {
        let c = temp("c");
        {
            let mut b = Biblioteca::abrir(&c).unwrap();
            b.adicionar("ip", "ip -br addr").unwrap();
        }
        let mut b = Biblioteca::abrir(&c).unwrap();
        assert_eq!(b.snippets.len(), 1);
        b.remover("ip").unwrap();
        assert!(Biblioteca::abrir(&c).unwrap().snippets.is_empty());
        assert!(b.remover("ip").is_err());
    }

    #[test]
    fn placeholders_sao_extraidos_sem_repetir() {
        let p = placeholders("scp {{arquivo}} {{usuario}}@{{host}}:{{arquivo}}");
        assert_eq!(p, vec!["arquivo", "usuario", "host"]);
        assert!(placeholders("ls -la").is_empty());
        assert!(placeholders("echo {{ sem fim").is_empty());
    }

    #[test]
    fn preenche_placeholders() {
        let valores = vec![
            ("arquivo".to_string(), "a.txt".to_string()),
            ("host".to_string(), "srv".to_string()),
        ];
        assert_eq!(
            preencher("scp {{arquivo}} {{host}}:/tmp {{x}}", &valores),
            "scp a.txt srv:/tmp {{x}}"
        );
    }

    #[test]
    fn recusa_entrada_vazia() {
        let mut b = Biblioteca::default();
        assert!(b.adicionar("", "ls").is_err());
        assert!(b.adicionar("x", "  ").is_err());
    }
}
