use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub protocol: u32,
    pub command: String,
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub focus_files: Vec<String>,
    #[serde(default)]
    pub changed_config_files: Vec<String>,
    #[serde(default)]
    pub snapshot_files: Vec<String>,
    pub scratch_root: Option<String>,
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub is_baseline: bool,
    #[serde(default)]
    pub correctness_rules: Vec<CorrectnessRule>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrectnessRule {
    pub analyzer_id: String,
    pub options: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub code: String,
    pub message: String,
    pub rule_id: Option<String>,
    pub context_id: Option<String>,
}
impl Reason {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            rule_id: None,
            context_id: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start_line: usize,
    pub start_column: usize,
    pub end_line: usize,
    pub end_column: usize,
}
impl Span {
    pub fn convert_to_utf16(&mut self, source: &str) {
        if let Some(line) = source.lines().nth(self.start_line.saturating_sub(1)) {
            self.start_column = 1 + line
                .chars()
                .take(self.start_column.saturating_sub(1))
                .map(char::len_utf16)
                .sum::<usize>();
        }
        if let Some(line) = source.lines().nth(self.end_line.saturating_sub(1)) {
            self.end_column = line
                .chars()
                .take(self.end_column)
                .map(char::len_utf16)
                .sum::<usize>()
                .max(1);
        }
    }
}

impl From<proc_macro2::Span> for Span {
    fn from(span: proc_macro2::Span) -> Self {
        let start = span.start();
        let end = span.end();
        Self {
            start_line: start.line,
            start_column: start.column + 1,
            end_line: end.line,
            end_column: end.column.max(1),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Method {
    pub unit_id: String,
    pub name: String,
    pub span: Span,
    pub complexity: usize,
    pub nesting: usize,
    pub code_lines: usize,
    pub parameter_count: usize,
    pub decisions: Vec<Decision>,
    pub nesting_points: Vec<Nesting>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub decision_kind: String,
    pub line: usize,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Nesting {
    pub construct_kind: String,
    pub line: usize,
    pub depth: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileFact {
    pub path: String,
    pub code_lines: usize,
    pub generated: bool,
    pub methods: Vec<Method>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeFact {
    pub unit_id: String,
    pub file: String,
    pub is_abstract: bool,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassFact {
    pub unit_id: String,
    pub name: String,
    pub locations: Vec<Location>,
    pub applicable: bool,
    pub nodes: Vec<Node>,
    pub edges: Vec<ClassEdge>,
    pub components: Vec<Vec<String>>,
}
#[derive(Clone, Serialize)]
pub struct Location {
    pub file: String,
    pub span: Span,
}
#[derive(Clone, Serialize)]
pub struct Node {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Serialize)]
pub struct ClassEdge {
    pub from: String,
    pub to: String,
    pub reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub analyzer_id: String,
    pub file: String,
    pub span: Span,
    pub message: String,
    pub unit_id: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub context_id: String,
    pub graph_context_id: String,
    pub language: String,
    pub config_path: String,
    pub framework: Option<String>,
    pub module_path: Option<String>,
    pub owned_files: Vec<String>,
    pub files: Vec<FileFact>,
    pub classes: Vec<ClassFact>,
    pub types: Vec<TypeFact>,
    pub diagnostics: Vec<Diagnostic>,
    pub failures: Vec<Reason>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub type_only: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphContext {
    pub context_id: String,
    pub edges: Vec<Edge>,
    pub file_imports: Vec<serde_json::Value>,
    pub support: Vec<serde_json::Value>,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Graph {
    pub modules: Vec<String>,
    pub edges: Vec<Edge>,
    pub file_imports: Vec<serde_json::Value>,
    pub unresolved: Vec<Reason>,
    pub contexts: Vec<GraphContext>,
}
#[derive(Clone, Serialize)]
pub struct Input {
    pub scope: String,
    pub path: String,
    pub sha256: String,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub language: String,
    pub analyzer_versions: BTreeMap<String, String>,
    pub contexts: Vec<Context>,
    pub graph: Graph,
    pub inputs: Vec<Input>,
    pub unowned_files: Vec<String>,
    pub failures: Vec<Reason>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub kind: String,
    pub text: String,
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub offset: usize,
}
#[derive(Serialize)]
pub struct FileTokens {
    pub path: String,
    pub tokens: Vec<Token>,
}
#[derive(Default, Serialize)]
pub struct Tokens {
    pub files: Vec<FileTokens>,
    pub failures: Vec<Reason>,
}
