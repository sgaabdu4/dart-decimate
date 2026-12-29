use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dependencies::{PackageScope, package_scopes};
use crate::generated::is_generated_dart_path;
use crate::graph::normalize_against;
use crate::package_map::find_package_config;
use crate::widgets::resolution::ClassKey;
use crate::{
    DartCombinatorKind, DeadCodeReport, DeclarationKind, DependencyKind, Location,
    MemberDeclaration, MemberKind, ScannedProject, TopLevelDeclaration,
};

mod duplicate_declarations;
mod extensions;
mod hierarchy;
use hierarchy::{InterfaceSkips, interface_skips};
mod index;
use index::ReachableCounts;
mod member_uses;
use member_uses::{ReachableMemberUses, is_unnamed_constructor};
pub(crate) mod path_filters;
mod private_type_leaks;
mod public_api;
use public_api::PublicApi;
mod riverpod;
mod semantic_evidence;
use duplicate_declarations::duplicate_declarations_across_libraries;
use extensions::extend_implicit_extension_references;
use path_filters::{is_bin_source, is_library_source, is_private, is_public_library_entry};
pub use private_type_leaks::PrivateTypeLeak;
use private_type_leaks::private_type_leaks;
use riverpod::extend_generated_provider_owner_references;
use semantic_evidence::semantic_report;

/// Symbol-level dead-code result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolReport {
    /// Public top-level declarations with no reachable syntactic references.
    pub unused_exports: Vec<UnusedExport>,
    /// Unused enum constants and conservative private class-like members.
    pub unused_members: Vec<UnusedMember>,
    /// Public signatures exposing same-library private types.
    pub private_type_leaks: Vec<PrivateTypeLeak>,
    /// Public API entries that expose multiple declarations with the same name.
    pub duplicate_exports: Vec<DuplicateExport>,
    /// Conservative Rust-native semantic evidence for retained candidates and type edges.
    pub semantic: crate::SemanticReport,
    /// Supertype names that SDK or package sources could not resolve for class member checks.
    #[serde(default, skip_serializing)]
    pub outside_types_unread: usize,
    /// Package folders, relative to the scan root, whose package config could not give those sources.
    #[serde(default, skip_serializing)]
    pub outside_unread_folders: Vec<(String, bool)>,
    /// Local imports whose file is missing, as package folder and file relative to that folder.
    #[serde(default, skip_serializing)]
    pub outside_missing_imports: Vec<MissingFile>,
}

/// A local import or part file that does not exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingFile {
    /// Package folder that owns the file, relative to the scan root when inside it.
    pub folder: String,
    /// File path relative to that folder.
    pub file: String,
    /// Whether a `part` directive names the file.
    pub part: bool,
}

/// Options for symbol-level dead-code analysis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolAnalysisOptions {
    /// Report public declarations in entry libraries when they are otherwise unused.
    pub include_entry_exports: bool,
    /// Report exported signatures that expose same-library private types.
    pub private_type_leaks: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnusedExport {
    pub path: PathBuf,
    pub kind: DeclarationKind,
    pub name: String,
    pub location: Location,
    pub reference_count: usize,
    pub safe_to_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnusedMember {
    pub path: PathBuf,
    pub owner: String,
    pub kind: MemberKind,
    pub name: String,
    pub location: Location,
    pub reference_count: usize,
    pub safe_to_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateExport {
    pub entry_path: PathBuf,
    pub name: String,
    pub declarations: Vec<DuplicateExportDeclaration>,
    pub safe_to_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateExportDeclaration {
    pub path: PathBuf,
    pub kind: DeclarationKind,
    pub location: Location,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolIndex {
    declarations: Vec<IndexedDeclaration>,
    members: Vec<IndexedMember>,
    references_by_name: BTreeMap<String, Vec<IndexedReference>>,
    qualified_references_by_name: BTreeMap<(String, String), Vec<IndexedReference>>,
    library_by_path: BTreeMap<PathBuf, PathBuf>,
    public_exports: BTreeSet<(PathBuf, String)>,
    public_exported_declarations: Vec<PublicExportedDeclaration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexedDeclaration {
    path: PathBuf,
    declaration: TopLevelDeclaration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexedMember {
    path: PathBuf,
    member: MemberDeclaration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexedReference {
    path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PublicExportedDeclaration {
    entry_path: PathBuf,
    path: PathBuf,
    declaration: TopLevelDeclaration,
}

/// Find the first conservative unused-export symbol findings.
#[must_use]
pub fn analyze_symbols(
    project: &ScannedProject,
    dead_code: Option<&DeadCodeReport>,
) -> SymbolReport {
    analyze_symbols_with_options(project, dead_code, SymbolAnalysisOptions::default())
}

/// Find conservative symbol findings with explicit analysis options.
#[must_use]
pub fn analyze_symbols_with_options(
    project: &ScannedProject,
    dead_code: Option<&DeadCodeReport>,
    options: SymbolAnalysisOptions,
) -> SymbolReport {
    let index = SymbolIndex::from_project(project);
    let mut duplicate_exports = duplicate_exports_from_public(&index.public_exported_declarations);
    if let Some(dead_code) = dead_code {
        let across_libraries =
            duplicate_declarations_across_libraries(project, dead_code, &index, &duplicate_exports);
        duplicate_exports.extend(across_libraries);
        duplicate_exports.sort_by(|left, right| {
            (&left.entry_path, &left.name).cmp(&(&right.entry_path, &right.name))
        });
    }
    let private_type_leaks = if options.private_type_leaks {
        private_type_leaks(project, &index)
    } else {
        Vec::new()
    };
    let (unused_exports, (unused_members, outside_types_unread, outside_unread)) =
        if let Some(dead_code) = dead_code {
            let reachable_files = dead_code
                .reachable_files
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>();
            let dead_files = dead_code
                .dead_files
                .iter()
                .map(|dead_file| dead_file.path.clone())
                .collect::<BTreeSet<_>>();
            let counts = index.reachable_counts(&reachable_files);
            (
                unused_exports(
                    project,
                    dead_code,
                    &index,
                    &counts,
                    (&reachable_files, &dead_files),
                    options,
                ),
                unused_members(
                    project,
                    dead_code,
                    &index,
                    &counts,
                    (&reachable_files, &dead_files),
                ),
            )
        } else {
            (Vec::new(), (Vec::new(), 0, UnreadOutside::default()))
        };
    let semantic = semantic_report(
        project,
        &index,
        &unused_exports,
        &unused_members,
        &private_type_leaks,
        &duplicate_exports,
    );

    SymbolReport {
        unused_exports,
        unused_members,
        private_type_leaks,
        duplicate_exports,
        semantic,
        outside_types_unread,
        outside_unread_folders: outside_unread.folders,
        outside_missing_imports: outside_unread.missing,
    }
}

/// Find conservative unused-export and duplicate-export symbol findings.
#[must_use]
pub fn analyze_unused_exports(
    project: &ScannedProject,
    dead_code: &DeadCodeReport,
) -> SymbolReport {
    analyze_symbols_with_options(project, Some(dead_code), SymbolAnalysisOptions::default())
}
fn unused_exports(
    project: &ScannedProject,
    dead_code: &DeadCodeReport,
    index: &SymbolIndex,
    counts: &ReachableCounts<'_>,
    (reachable_files, dead_files): (&BTreeSet<PathBuf>, &BTreeSet<PathBuf>),
    options: SymbolAnalysisOptions,
) -> Vec<UnusedExport> {
    let entry_points = dead_code
        .entry_points
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();

    let mut unused_exports = index
        .declarations
        .iter()
        .filter_map(|declaration| {
            unused_export_from_declaration(
                project,
                index,
                counts,
                (reachable_files, &entry_points, dead_files),
                declaration,
                options,
            )
        })
        .collect::<Vec<_>>();

    unused_exports.sort_by(|left, right| {
        (
            &left.path,
            left.location.line,
            left.location.column,
            &left.name,
        )
            .cmp(&(
                &right.path,
                right.location.line,
                right.location.column,
                &right.name,
            ))
    });

    unused_exports
}

fn unused_members(
    project: &ScannedProject,
    dead_code: &DeadCodeReport,
    index: &SymbolIndex,
    counts: &ReachableCounts<'_>,
    (reachable_files, dead_files): (&BTreeSet<PathBuf>, &BTreeSet<PathBuf>),
) -> (Vec<UnusedMember>, usize, UnreadOutside) {
    let public_members = PublicMemberContext::new(project, dead_code, index);
    let member_uses = ReachableMemberUses::new(project, index, reachable_files);
    let mut unused_members = index
        .members
        .iter()
        .filter_map(|member| {
            unused_member_from_declaration(
                project,
                index,
                (counts, &member_uses),
                (reachable_files, dead_files),
                &public_members,
                member,
            )
        })
        .collect::<Vec<_>>();

    unused_members.sort_by(|left, right| {
        (
            &left.path,
            left.location.line,
            left.location.column,
            &left.owner,
            &left.name,
        )
            .cmp(&(
                &right.path,
                right.location.line,
                right.location.column,
                &right.owner,
                &right.name,
            ))
    });
    let mut seen = BTreeSet::new();
    unused_members.retain(|member| {
        seen.insert((
            member.path.clone(),
            member.owner.clone(),
            member.name.clone(),
            member.kind == MemberKind::Constructor,
        ))
    });

    let skips = &public_members.interface_skips;
    let base = nearest_package(&project.root.join("pubspec.yaml"), &project.root);
    let folders = skips
        .unread_packages
        .iter()
        .filter(|package| {
            let has_missing = skips
                .missing_imports
                .keys()
                .any(|file| nearest_package(file, &project.root) == **package);
            let config = find_package_config(package);
            !has_missing || config.is_none_or(|config| skips.config_gaps.contains(&config))
        })
        .map(|package| {
            let flutter = std::fs::read_to_string(package.join("pubspec.yaml"))
                .is_ok_and(|pubspec| pubspec.contains("sdk: flutter"));
            (package_folder(&base, package), flutter)
        })
        .collect();
    let missing = skips
        .missing_imports
        .iter()
        .map(|(file, part)| {
            let folder = nearest_package(file, &project.root);
            MissingFile {
                folder: package_folder(&base, &folder),
                file: package_folder(&folder, file),
                part: *part,
            }
        })
        .collect();
    (
        unused_members,
        skips.unread_names.len(),
        UnreadOutside { folders, missing },
    )
}

#[derive(Default)]
struct UnreadOutside {
    folders: Vec<(String, bool)>,
    missing: Vec<MissingFile>,
}

fn reachable_missing_files(
    project: &ScannedProject,
    unread_libraries: &BTreeSet<PathBuf>,
) -> BTreeMap<PathBuf, bool> {
    let scanned = project
        .files
        .iter()
        .map(|file| (normalize_against(&project.root, &file.path), file))
        .collect::<BTreeMap<_, _>>();
    let mut missing = BTreeMap::new();
    let mut visited = BTreeSet::new();
    let mut pending = unread_libraries.iter().cloned().collect::<Vec<_>>();
    while let Some(path) = pending.pop() {
        if !visited.insert(path.clone()) {
            continue;
        }
        let parsed;
        let file = if let Some(file) = scanned.get(&path) {
            *file
        } else if let Some(file) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|source| crate::extract::extract_dart_outline(&path, &source).ok())
        {
            parsed = file;
            &parsed
        } else {
            continue;
        };
        let directives = file
            .imports
            .iter()
            .map(|import| (&import.uri, false))
            .chain(file.exports.iter().map(|export| (&export.uri, false)))
            .chain(file.parts.iter().map(|part| (&part.uri, true)));
        for (uri, part) in directives {
            if uri.starts_with("dart:") {
                continue;
            }
            let Some((target, local)) = project.graph.resolve_specifier(&path, uri) else {
                continue;
            };
            if !local {
                continue;
            }
            if target.is_file() {
                pending.push(target);
            } else {
                missing.insert(target, part);
            }
        }
    }
    missing
}

fn nearest_package(file: &Path, fallback: &Path) -> PathBuf {
    file.ancestors()
        .find(|folder| folder.join("pubspec.yaml").is_file())
        .map_or_else(|| fallback.to_path_buf(), Path::to_path_buf)
}

fn package_folder(root: &Path, package: &Path) -> String {
    let folder = package
        .strip_prefix(root)
        .unwrap_or(package)
        .to_string_lossy()
        .into_owned();
    if std::path::MAIN_SEPARATOR == '\\' {
        folder.replace('\\', "/")
    } else {
        folder
    }
}

fn unused_export_from_declaration(
    project: &ScannedProject,
    index: &SymbolIndex,
    counts: &ReachableCounts<'_>,
    (reachable_files, entry_points, dead_files): (
        &BTreeSet<PathBuf>,
        &BTreeSet<PathBuf>,
        &BTreeSet<PathBuf>,
    ),
    indexed: &IndexedDeclaration,
    options: SymbolAnalysisOptions,
) -> Option<UnusedExport> {
    if !indexed.path.starts_with(&project.root)
        || !reachable_files.contains(&indexed.path)
        || (entry_points.contains(&indexed.path)
            && (!options.include_entry_exports || indexed.declaration.name == "main"))
        || dead_files.contains(&indexed.path)
        || is_private(&indexed.declaration.name)
        || is_generated_dart_path(&indexed.path)
        || !is_library_source(&project.root, &indexed.path)
    {
        return None;
    }

    let reference_count = counts.reference_count(&indexed.declaration.name);
    let public_export = index.is_public_export(&indexed.path, &indexed.declaration.name)
        && !(options.include_entry_exports && entry_points.contains(&indexed.path));
    if reference_count != 0 || public_export {
        return None;
    }

    Some(UnusedExport {
        path: indexed.path.clone(),
        kind: indexed.declaration.kind,
        name: indexed.declaration.name.clone(),
        location: indexed.declaration.location,
        reference_count,
        safe_to_delete: is_simple_unused_declaration(counts, indexed),
    })
}

fn is_simple_unused_declaration(
    counts: &ReachableCounts<'_>,
    indexed: &IndexedDeclaration,
) -> bool {
    let range = indexed.declaration.range;
    range.start_line == range.end_line
        && counts.declarations_on_line(&indexed.path, indexed.declaration.location.line) == 1
}

fn unused_member_from_declaration(
    project: &ScannedProject,
    index: &SymbolIndex,
    (counts, member_uses): (&ReachableCounts<'_>, &ReachableMemberUses<'_>),
    (reachable_files, dead_files): (&BTreeSet<PathBuf>, &BTreeSet<PathBuf>),
    public_members: &PublicMemberContext,
    indexed: &IndexedMember,
) -> Option<UnusedMember> {
    if !indexed.path.starts_with(&project.root)
        || !reachable_files.contains(&indexed.path)
        || dead_files.contains(&indexed.path)
        || is_generated_dart_path(&indexed.path)
        || !public_members.in_checked_source(&project.root, &indexed.path)
        || !should_check_member(index, public_members, indexed)
    {
        return None;
    }

    let reference_count = if indexed.member.kind == MemberKind::EnumConstant {
        counts.qualified_reference_count(&indexed.member.owner, &indexed.member.name)
            + counts.dot_shorthand_reference_count(&indexed.member.name)
            + counts.qualified_reference_count(&indexed.member.owner, "values")
    } else if indexed.member.kind == MemberKind::Operator {
        member_uses.operator_count(counts, indexed)
    } else if indexed.member.kind == MemberKind::Constructor {
        member_uses.constructor_count(index, counts, indexed)
    } else if is_private(&indexed.member.name) {
        let library = index.library_path(&indexed.path);
        counts.private_library_reference_count(&indexed.member.name, library)
    } else {
        counts.reference_count(&indexed.member.name)
    };
    if reference_count != 0
        || (indexed.member.kind == MemberKind::Constructor
            && member_uses.class_needs_constructor(index, counts, indexed))
    {
        return None;
    }

    Some(UnusedMember {
        path: indexed.path.clone(),
        owner: indexed.member.owner.clone(),
        kind: indexed.member.kind,
        name: if is_unnamed_constructor(indexed) {
            "new".to_owned()
        } else {
            indexed.member.name.clone()
        },
        location: indexed.member.location,
        reference_count,
        safe_to_delete: false,
    })
}

fn should_check_member(
    index: &SymbolIndex,
    public_members: &PublicMemberContext,
    indexed: &IndexedMember,
) -> bool {
    match indexed.member.kind {
        MemberKind::EnumConstant => {
            !is_private(&indexed.member.name)
                && !index.is_public_export(&indexed.path, &indexed.member.owner)
                && !public_members
                    .public_api
                    .exports(&indexed.path, &indexed.member.owner)
        }
        MemberKind::Field | MemberKind::Getter | MemberKind::Setter | MemberKind::Method => {
            is_private(&indexed.member.name) || public_members.checks(index, indexed)
        }
        MemberKind::Operator => public_members.checks(index, indexed),
        MemberKind::Constructor => public_members.checks_constructor(index, indexed),
    }
}

const CONTRACT_MEMBER_NAMES: &[&str] = &[
    "==",
    "build",
    "call",
    "createState",
    "fromJson",
    "hashCode",
    "noSuchMethod",
    "toJson",
    "toString",
];

struct PublicMemberContext {
    root: PathBuf,
    generated_part_libraries: BTreeSet<PathBuf>,
    entry_points: BTreeSet<PathBuf>,
    packages: Vec<PackageScope>,
    public_api: PublicApi,
    interface_skips: InterfaceSkips,
}

fn owning_scope<'scope>(
    packages: &'scope [PackageScope],
    path: &Path,
) -> Option<&'scope PackageScope> {
    packages
        .iter()
        .filter(|scope| path.starts_with(&scope.root))
        .max_by_key(|scope| scope.root.components().count())
}

impl PublicMemberContext {
    fn new(project: &ScannedProject, dead_code: &DeadCodeReport, index: &SymbolIndex) -> Self {
        let packages = package_scopes(&project.root, &project.ignore_patterns);
        let exported = public_exported_declarations_from(project, |path| {
            owning_scope(&packages, path).map_or_else(
                || is_public_library_entry(&project.root, path),
                |scope| !scope.application && is_public_library_entry(&scope.root, path),
            )
        });
        let mut public_api = PublicApi::new(project, index, &exported, |path| {
            owning_scope(&packages, path).is_some_and(|scope| scope.application)
        });
        let interface_skips = interface_skips(project, index, &mut public_api);
        Self {
            root: project.root.clone(),
            interface_skips,
            packages,
            public_api,
            generated_part_libraries: project
                .files
                .iter()
                .filter(|file| {
                    file.parts
                        .iter()
                        .any(|part| is_generated_dart_path(Path::new(&part.uri)))
                })
                .map(|file| {
                    index
                        .library_path(&normalize_against(&project.root, &file.path))
                        .to_path_buf()
                })
                .collect(),
            entry_points: dead_code.entry_points.iter().cloned().collect(),
        }
    }

    fn in_checked_source(&self, root: &Path, path: &Path) -> bool {
        let root = owning_scope(&self.packages, path).map_or(root, |scope| scope.root.as_path());
        is_library_source(root, path) || is_bin_source(root, path)
    }

    fn is_runtime_entry(&self, root: &Path, path: &Path) -> bool {
        let scope = owning_scope(&self.packages, path);
        self.entry_points.contains(path)
            && scope.is_none_or(|scope| !scope.application)
            && !is_bin_source(scope.map_or(root, |scope| scope.root.as_path()), path)
    }

    fn checks(&self, index: &SymbolIndex, indexed: &IndexedMember) -> bool {
        self.is_open(index, indexed)
            && self.is_internal(indexed)
            && !self.public_api.hands_out(indexed)
            && !self.interface_skips.protects(
                &ClassKey {
                    path: indexed.path.clone(),
                    name: indexed.member.owner.clone(),
                },
                &indexed.member.name,
            )
    }

    fn checks_constructor(&self, index: &SymbolIndex, indexed: &IndexedMember) -> bool {
        self.is_open(index, indexed)
            && (is_private(&indexed.member.name) || self.is_internal(indexed))
    }

    fn is_internal(&self, indexed: &IndexedMember) -> bool {
        !self.is_runtime_entry(&self.root, &indexed.path)
            && !self.public_api.names_owner_of(indexed)
    }

    fn is_open(&self, index: &SymbolIndex, indexed: &IndexedMember) -> bool {
        !indexed.member.contract
            && !CONTRACT_MEMBER_NAMES.contains(&indexed.member.name.as_str())
            && !self
                .generated_part_libraries
                .contains(index.library_path(&indexed.path))
    }
}

fn library_by_path(project: &ScannedProject) -> BTreeMap<PathBuf, PathBuf> {
    let dependencies = project.graph.dependencies();
    let part_edges = dependencies
        .iter()
        .filter(|edge| edge.kind == DependencyKind::Part)
        .cloned()
        .collect::<Vec<_>>();
    let mut libraries = project
        .files
        .iter()
        .map(|file| {
            let path = normalize_against(&project.root, &file.path);
            (path.clone(), path)
        })
        .collect::<BTreeMap<_, _>>();

    for edge in &part_edges {
        for path in library_paths(&part_edges, &edge.from_path) {
            libraries.insert(path, edge.from_path.clone());
        }
    }

    libraries
}

fn public_exported_declarations(project: &ScannedProject) -> Vec<PublicExportedDeclaration> {
    public_exported_declarations_from(project, |path| is_public_library_entry(&project.root, path))
}

fn public_exported_declarations_from(
    project: &ScannedProject,
    is_public_entry: impl Fn(&Path) -> bool,
) -> Vec<PublicExportedDeclaration> {
    let declarations = declarations_by_path(project);
    let public_entry_files = project
        .files
        .iter()
        .map(|file| normalize_against(&project.root, &file.path))
        .filter(|path| is_public_entry(path))
        .collect::<BTreeSet<_>>();

    let dependencies = project.graph.dependencies();
    let export_edges = dependencies
        .iter()
        .filter(|edge| edge.kind == DependencyKind::Export)
        .cloned()
        .collect::<Vec<_>>();
    let part_edges = dependencies
        .iter()
        .filter(|edge| edge.kind == DependencyKind::Part)
        .cloned()
        .collect::<Vec<_>>();
    let mut exported = Vec::new();
    for public_entry in public_entry_files {
        extend_library_declarations(
            &declarations,
            &part_edges,
            &public_entry,
            &public_entry,
            None,
            &mut exported,
        );

        collect_public_exports(
            &export_edges,
            &part_edges,
            &declarations,
            &public_entry,
            &public_entry,
            &[],
            &mut exported,
        );
    }

    exported
}

fn collect_public_exports(
    export_edges: &[crate::ResolvedDependency],
    part_edges: &[crate::ResolvedDependency],
    declarations: &BTreeMap<PathBuf, Vec<TopLevelDeclaration>>,
    entry_path: &Path,
    from_path: &Path,
    chain: &[crate::DependencyVisibility],
    exported: &mut Vec<PublicExportedDeclaration>,
) {
    if chain.len() > 8 {
        return;
    }

    for edge in export_edges
        .iter()
        .filter(|edge| edge.from_path == from_path)
    {
        let mut next_chain = chain.to_owned();
        next_chain.push(edge.visibility.clone());

        extend_library_declarations(
            declarations,
            part_edges,
            entry_path,
            &edge.to_path,
            Some(&next_chain),
            exported,
        );

        collect_public_exports(
            export_edges,
            part_edges,
            declarations,
            entry_path,
            &edge.to_path,
            &next_chain,
            exported,
        );
    }
}

fn extend_library_declarations(
    declarations: &BTreeMap<PathBuf, Vec<TopLevelDeclaration>>,
    part_edges: &[crate::ResolvedDependency],
    entry_path: &Path,
    library_path: &Path,
    chain: Option<&[crate::DependencyVisibility]>,
    exported: &mut Vec<PublicExportedDeclaration>,
) {
    for path in library_paths(part_edges, library_path) {
        let Some(declarations) = declarations.get(&path) else {
            continue;
        };
        exported.extend(
            declarations
                .iter()
                .filter(|declaration| {
                    chain.is_none_or(|chain| is_visible_through_chain(&declaration.name, chain))
                })
                .cloned()
                .map(|declaration| PublicExportedDeclaration {
                    entry_path: entry_path.to_path_buf(),
                    path: path.clone(),
                    declaration,
                }),
        );
    }
}

fn library_paths(part_edges: &[crate::ResolvedDependency], library_path: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::from([library_path.to_path_buf()]);
    let mut seen = BTreeSet::from([library_path.to_path_buf()]);
    let mut index = 0;

    while let Some(path) = paths.get(index).cloned() {
        index += 1;
        for edge in part_edges.iter().filter(|edge| edge.from_path == path) {
            if seen.insert(edge.to_path.clone()) {
                paths.push(edge.to_path.clone());
            }
        }
    }

    paths
}

fn duplicate_exports_from_public(
    exported_declarations: &[PublicExportedDeclaration],
) -> Vec<DuplicateExport> {
    let mut grouped =
        BTreeMap::<(PathBuf, String), BTreeMap<PathBuf, DuplicateExportDeclaration>>::new();

    for exported in exported_declarations {
        if is_private(&exported.declaration.name) {
            continue;
        }

        grouped
            .entry((
                exported.entry_path.clone(),
                exported.declaration.name.clone(),
            ))
            .or_default()
            .entry(exported.path.clone())
            .or_insert_with(|| DuplicateExportDeclaration {
                path: exported.path.clone(),
                kind: exported.declaration.kind,
                location: exported.declaration.location,
            });
    }

    let mut duplicates = grouped
        .into_iter()
        .filter_map(|((entry_path, name), declarations_by_path)| {
            if declarations_by_path.len() < 2 {
                return None;
            }

            Some(DuplicateExport {
                entry_path,
                name,
                declarations: declarations_by_path.into_values().collect(),
                safe_to_delete: false,
            })
        })
        .collect::<Vec<_>>();

    duplicates.sort_by(|left, right| {
        (&left.entry_path, &left.name).cmp(&(&right.entry_path, &right.name))
    });
    duplicates
}

fn declarations_by_path(project: &ScannedProject) -> BTreeMap<PathBuf, Vec<TopLevelDeclaration>> {
    project
        .files
        .iter()
        .map(|file| {
            (
                normalize_against(&project.root, &file.path),
                file.declarations.clone(),
            )
        })
        .collect()
}

fn is_visible_through_export(name: &str, combinators: &[crate::DartCombinator]) -> bool {
    let mut visible = true;
    for combinator in combinators {
        match combinator.kind {
            DartCombinatorKind::Show => {
                visible = combinator.names.iter().any(|shown| shown == name);
            }
            DartCombinatorKind::Hide => {
                if combinator.names.iter().any(|hidden| hidden == name) {
                    visible = false;
                }
            }
        }
    }
    visible
}

fn is_visible_through_chain(name: &str, chain: &[crate::DependencyVisibility]) -> bool {
    chain
        .iter()
        .all(|visibility| is_visible_through_export(name, &visibility.combinators))
}

#[cfg(test)]
mod tests;
