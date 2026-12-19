use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
pub struct Metadata {
    pub packages: Vec<Package>,
    pub workspace_root: PathBuf,
    pub resolve: Option<Resolve>,
}
#[derive(Deserialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub manifest_path: PathBuf,
    pub targets: Vec<Target>,
    #[serde(default)]
    pub dependencies: Vec<ManifestDependency>,
    #[serde(default)]
    pub features: std::collections::BTreeMap<String, Vec<String>>,
}
#[derive(Deserialize)]
pub struct ManifestDependency {
    pub name: String,
    pub rename: Option<String>,
    pub path: Option<PathBuf>,
    pub kind: Option<String>,
    pub target: Option<String>,
    pub optional: bool,
}
#[derive(Clone, Deserialize)]
pub struct Target {
    pub name: String,
    pub kind: Vec<String>,
    pub src_path: PathBuf,
}
#[derive(Deserialize)]
pub struct Resolve {
    pub nodes: Vec<ResolvedNode>,
}
#[derive(Deserialize)]
pub struct ResolvedNode {
    pub id: String,
    pub deps: Vec<Dependency>,
}
#[derive(Deserialize)]
pub struct Dependency {
    pub pkg: String,
    pub dep_kinds: Vec<DependencyKind>,
}
#[derive(Deserialize)]
pub struct DependencyKind {
    pub kind: Option<String>,
}

#[derive(Deserialize)]
pub struct Message {
    pub reason: String,
    pub package_id: Option<String>,
    pub message: Option<CompilerDiagnostic>,
    pub success: Option<bool>,
    #[serde(default)]
    pub cfgs: Vec<String>,
    pub out_dir: Option<PathBuf>,
}
#[derive(Deserialize)]
pub struct CompilerDiagnostic {
    pub code: Option<DiagnosticCode>,
    pub message: String,
    pub level: String,
    pub spans: Vec<DiagnosticSpan>,
}
#[derive(Deserialize)]
pub struct DiagnosticCode {
    pub code: String,
}
#[derive(Clone, Deserialize)]
pub struct DiagnosticSpan {
    pub file_name: String,
    pub line_start: usize,
    pub line_end: usize,
    pub column_start: usize,
    pub column_end: usize,
    pub is_primary: bool,
    pub expansion: Option<Box<Expansion>>,
}
#[derive(Clone, Deserialize)]
pub struct Expansion {
    pub span: DiagnosticSpan,
}
