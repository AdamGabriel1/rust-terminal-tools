//! Parser de links/tags/títulos, grafo de backlinks e busca determinística.

mod fuzzy;
mod graph;
mod parser;

pub use fuzzy::{fold, fuzzy_score, search_notes, ContentMatch, ContentQuery};
pub use graph::{is_note_path, stem, Backlink, CaseMode, Graph, Resolved, Unresolved};
pub use parser::{parse, section_key, Heading, Link, ParsedDoc, Tag};
