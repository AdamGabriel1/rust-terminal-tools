//! Mede o espaço que pastas e arquivos ocupam e monta relatórios em texto ou JSON.
//!
//! Por padrão mede o espaço real em disco (blocos alocados, como `du`), conta cada
//! hardlink uma única vez e não segue links simbólicos. Opções permitem medir o
//! tamanho aparente, ficar dentro de um único sistema de arquivos e ignorar nomes.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Como medir e o que incluir.
#[derive(Debug, Clone, Default)]
pub struct Opcoes {
    /// Usa o tamanho aparente do arquivo em vez dos blocos alocados.
    pub aparente: bool,
    /// Não entra em pontos de montagem de outros sistemas de arquivos.
    pub um_filesystem: bool,
    /// Nomes (de qualquer nível) que não devem ser medidos.
    pub ignorar: Vec<String>,
}

/// Um item medido.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub caminho: PathBuf,
    pub nome: String,
    pub bytes: u64,
    pub eh_dir: bool,
    pub filhos: Vec<Item>,
}

/// Estado compartilhado durante a medição: hardlinks já contados e o dispositivo raiz.
struct Medidor<'a> {
    op: &'a Opcoes,
    vistos: HashSet<(u64, u64)>,
    dispositivo: Option<u64>,
}

#[cfg(unix)]
fn metricas(m: &fs::Metadata, aparente: bool) -> u64 {
    use std::os::unix::fs::MetadataExt;
    if aparente {
        m.len()
    } else {
        m.blocks() * 512
    }
}

#[cfg(not(unix))]
fn metricas(m: &fs::Metadata, _aparente: bool) -> u64 {
    m.len()
}

#[cfg(unix)]
fn identidade(m: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}

#[cfg(not(unix))]
fn identidade(_m: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(unix)]
fn nlinks(m: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.nlink()
}

#[cfg(not(unix))]
fn nlinks(_m: &fs::Metadata) -> u64 {
    1
}

#[cfg(unix)]
fn dispositivo(m: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.dev()
}

#[cfg(not(unix))]
fn dispositivo(_m: &fs::Metadata) -> u64 {
    0
}

impl<'a> Medidor<'a> {
    fn novo(op: &'a Opcoes) -> Self {
        Medidor {
            op,
            vistos: HashSet::new(),
            dispositivo: None,
        }
    }

    /// Mede um caminho (recursivamente, se for pasta). Devolve os bytes e, se pedido, a árvore.
    fn medir(
        &mut self,
        caminho: &Path,
        arvore: bool,
        nivel: usize,
        max_nivel: usize,
    ) -> io::Result<(u64, Vec<Item>)> {
        let meta = fs::symlink_metadata(caminho)?;
        if self.dispositivo.is_none() {
            self.dispositivo = Some(dispositivo(&meta));
        }
        let mut filhos = Vec::new();
        if !meta.is_dir() {
            // Hardlink já contado em outro lugar: não soma de novo.
            if nlinks(&meta) > 1 && !self.vistos.insert(identidade(&meta)) {
                return Ok((0, filhos));
            }
            return Ok((metricas(&meta, self.op.aparente), filhos));
        }
        if self.op.um_filesystem && Some(dispositivo(&meta)) != self.dispositivo {
            return Ok((0, filhos));
        }
        let mut total = metricas(&meta, self.op.aparente);
        let entradas = match fs::read_dir(caminho) {
            Ok(e) => e,
            Err(_) => return Ok((total, filhos)), // sem permissão de leitura: conta só a própria pasta
        };
        for e in entradas.flatten() {
            let nome = e.file_name().to_string_lossy().into_owned();
            if self.op.ignorar.iter().any(|i| i == &nome) {
                continue;
            }
            let p = e.path();
            let (bytes, sub) =
                match self.medir(&p, arvore && nivel < max_nivel, nivel + 1, max_nivel) {
                    Ok(r) => r,
                    Err(_) => continue,
                };
            total += bytes;
            if arvore && nivel < max_nivel {
                let eh_dir = fs::symlink_metadata(&p)
                    .map(|m| m.is_dir())
                    .unwrap_or(false);
                filhos.push(Item {
                    caminho: p,
                    nome,
                    bytes,
                    eh_dir,
                    filhos: sub,
                });
            }
        }
        Ok((total, filhos))
    }
}

/// Soma o espaço de `dir` (ou do arquivo `dir`), conforme `op`.
pub fn tamanho(dir: &Path, op: &Opcoes) -> io::Result<u64> {
    Medidor::novo(op).medir(dir, false, 0, 0).map(|(b, _)| b)
}

/// Lista os `n` filhos diretos de `dir`, do maior para o menor, com árvore até `profundidade` níveis.
pub fn itens(dir: &Path, n: usize, profundidade: usize, op: &Opcoes) -> io::Result<Vec<Item>> {
    let mut medidor = Medidor::novo(op);
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "o caminho não é uma pasta",
        ));
    }
    // O dispositivo da própria pasta pedida é a referência para -x.
    medidor.dispositivo = Some(dispositivo(&meta));
    let mut lista = Vec::new();
    let entradas = fs::read_dir(dir)?;
    for e in entradas.flatten() {
        let nome = e.file_name().to_string_lossy().into_owned();
        if op.ignorar.iter().any(|i| i == &nome) {
            continue;
        }
        let p = e.path();
        let eh_dir = fs::symlink_metadata(&p)
            .map(|m| m.is_dir())
            .unwrap_or(false);
        let (bytes, filhos) = match medidor.medir(&p, profundidade > 1, 1, profundidade) {
            Ok(r) => r,
            Err(_) => continue,
        };
        lista.push(Item {
            caminho: p,
            nome,
            bytes,
            eh_dir,
            filhos,
        });
    }
    ordenar(&mut lista);
    lista.truncate(n);
    Ok(lista)
}

/// Do maior para o menor; empates por nome, para a saída ser estável.
fn ordenar(itens: &mut [Item]) {
    itens.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.nome.cmp(&b.nome)));
}

/// Formata bytes em unidade legível (base 1024).
pub fn formatar(bytes: u64) -> String {
    const UNIDADES: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNIDADES.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNIDADES[i])
    }
}

/// Barra proporcional ao valor (`largura` caracteres no máximo).
pub fn barra(valor: u64, maximo: u64, largura: usize) -> String {
    if maximo == 0 {
        return String::new();
    }
    let cheios = ((valor as f64 / maximo as f64) * largura as f64).round() as usize;
    "█".repeat(cheios.min(largura))
}

/// Relatório em texto. Filhos aparecem indentados quando há profundidade > 1.
pub fn relatorio_texto(raiz: &Path, itens: &[Item]) -> String {
    let max = itens.iter().map(|i| i.bytes).max().unwrap_or(0);
    let total: u64 = itens.iter().map(|i| i.bytes).sum();
    let mut out = format!("{}  (total listado: {})\n", raiz.display(), formatar(total));
    escrever_nivel(&mut out, itens, max, 0);
    out
}

fn escrever_nivel(out: &mut String, itens: &[Item], max: u64, recuo: usize) {
    for it in itens {
        let marca = if it.eh_dir { "/" } else { "" };
        out.push_str(&format!(
            "{:>10}  {:<30} {}{}{}\n",
            formatar(it.bytes),
            barra(it.bytes, max, 30),
            "  ".repeat(recuo),
            it.nome,
            marca
        ));
        let max_filho = it.filhos.iter().map(|f| f.bytes).max().unwrap_or(0);
        escrever_nivel(out, &it.filhos, max_filho, recuo + 1);
    }
}

/// Relatório em JSON (sem dependências externas).
pub fn relatorio_json(raiz: &Path, itens: &[Item]) -> String {
    let mut out = String::new();
    out.push_str("{\"raiz\":");
    out.push_str(&json_str(&raiz.display().to_string()));
    out.push_str(",\"itens\":");
    json_itens(&mut out, itens);
    out.push('}');
    out
}

fn json_itens(out: &mut String, itens: &[Item]) {
    out.push('[');
    for (i, it) in itens.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"nome\":");
        out.push_str(&json_str(&it.nome));
        out.push_str(&format!(
            ",\"bytes\":{},\"pasta\":{},\"filhos\":",
            it.bytes, it.eh_dir
        ));
        json_itens(out, &it.filhos);
        out.push('}');
    }
    out.push(']');
}

/// Escapa uma string para JSON.
pub fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod testes {
    use super::*;

    fn temp(nome: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ocupa-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn formata_unidades() {
        assert_eq!(formatar(512), "512 B");
        assert_eq!(formatar(1024), "1.0 KiB");
        assert_eq!(formatar(1536), "1.5 KiB");
        assert_eq!(formatar(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }

    #[test]
    fn barra_proporcional() {
        assert_eq!(barra(50, 100, 10).chars().count(), 5);
        assert_eq!(barra(0, 0, 10), "");
    }

    #[test]
    fn ordena_do_maior_para_o_menor() {
        let dir = temp("ordem");
        fs::create_dir_all(dir.join("pequena")).unwrap();
        fs::create_dir_all(dir.join("grande/sub")).unwrap();
        fs::write(dir.join("pequena/a.txt"), vec![0u8; 10]).unwrap();
        fs::write(dir.join("grande/sub/b.bin"), vec![0u8; 100_000]).unwrap();

        let lista = itens(
            &dir,
            10,
            1,
            &Opcoes {
                aparente: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(lista[0].nome, "grande");
        assert!(lista[0].bytes >= 100_000);
        assert_eq!(lista[1].nome, "pequena");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hardlink_conta_uma_vez() {
        // Um arquivo com um hardlink extra deve contar uma única vez.
        let solo = temp("hardlink-solo");
        fs::write(solo.join("original.bin"), vec![0u8; 50_000]).unwrap();
        let com_link = temp("hardlink-link");
        fs::write(com_link.join("original.bin"), vec![0u8; 50_000]).unwrap();
        fs::hard_link(com_link.join("original.bin"), com_link.join("espelho.bin")).unwrap();

        let op = Opcoes {
            aparente: true,
            ..Default::default()
        };
        // Desconta o tamanho da própria pasta, que muda com cada entrada nova.
        let proprio = |d: &Path| fs::symlink_metadata(d).unwrap().len();
        assert_eq!(
            tamanho(&com_link, &op).unwrap() - proprio(&com_link),
            50_000
        );
        assert_eq!(tamanho(&solo, &op).unwrap() - proprio(&solo), 50_000);
        fs::remove_dir_all(&solo).unwrap();
        fs::remove_dir_all(&com_link).unwrap();
    }

    #[test]
    fn ignorar_remove_nomes() {
        let dir = temp("ignorar");
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(dir.join("node_modules/grande.js"), vec![0u8; 80_000]).unwrap();
        fs::write(dir.join("src.rs"), vec![0u8; 10]).unwrap();
        let op = Opcoes {
            aparente: true,
            ignorar: vec!["node_modules".into()],
            ..Default::default()
        };
        let lista = itens(&dir, 10, 1, &op).unwrap();
        assert!(lista.iter().all(|i| i.nome != "node_modules"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn profundidade_monta_arvore() {
        let dir = temp("arvore");
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/b/c.txt"), vec![0u8; 10]).unwrap();
        let op = Opcoes {
            aparente: true,
            ..Default::default()
        };
        let lista = itens(&dir, 10, 3, &op).unwrap();
        let a = &lista[0];
        assert_eq!(a.nome, "a");
        assert_eq!(a.filhos[0].nome, "b");
        assert_eq!(a.filhos[0].filhos[0].nome, "c.txt");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn json_escapa_e_tem_forma_certa() {
        assert_eq!(json_str("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        let dir = temp("json");
        fs::write(dir.join("x.txt"), b"abc").unwrap();
        let lista = itens(
            &dir,
            10,
            1,
            &Opcoes {
                aparente: true,
                ..Default::default()
            },
        )
        .unwrap();
        let s = relatorio_json(&dir, &lista);
        assert!(
            s.starts_with("{\"raiz\":") && s.contains("\"nome\":\"x.txt\"") && s.ends_with("]}")
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
