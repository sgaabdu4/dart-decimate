use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::extract::is_unnamed_extension;
use crate::graph::normalize_against;
use crate::widgets::resolution::ClassKey;
use crate::{DeclarationKind, IdentifierReference, MemberKind, ScannedProject};

use super::hierarchy::HierarchyClass;
use super::{IndexedMember, PublicExportedDeclaration, SymbolIndex};

/// What users of a published package can name, inherit or be handed.
pub(super) struct PublicApi {
    exported: BTreeSet<ClassKey>,
    inherited: BTreeSet<ClassKey>,
    handed_out: BTreeMap<ClassKey, DeclarationKind>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Span<'a> {
    path: &'a Path,
    start_line: usize,
    end_line: usize,
}

impl PublicApi {
    pub(super) fn new(
        project: &ScannedProject,
        index: &SymbolIndex,
        exported: &[PublicExportedDeclaration],
        in_application: impl Fn(&Path) -> bool,
    ) -> Self {
        Self {
            exported: exported
                .iter()
                .map(|exported| ClassKey {
                    path: exported.path.clone(),
                    name: exported.declaration.name.clone(),
                })
                .collect(),
            inherited: BTreeSet::new(),
            handed_out: handed_out(project, index, exported, in_application),
        }
    }

    pub(super) fn follow_supertypes(&mut self, classes: &BTreeMap<ClassKey, HierarchyClass>) {
        let mut pending = self.exported.iter().cloned().collect::<Vec<_>>();
        while let Some(class) = pending.pop() {
            let Some(links) = classes.get(&class) else {
                continue;
            };
            for supertype in links
                .extended
                .iter()
                .chain(&links.mixed)
                .chain(&links.implemented)
            {
                if self.inherited.insert(supertype.clone()) {
                    pending.push(supertype.clone());
                }
            }
        }
    }

    pub(super) fn exports(&self, path: &Path, owner: &str) -> bool {
        self.exported.contains(&key(path, owner))
    }

    pub(super) fn names_owner_of(&self, indexed: &IndexedMember) -> bool {
        let owner = key(&indexed.path, &indexed.member.owner);
        self.exported.contains(&owner) || self.inherited.contains(&owner)
    }

    pub(super) fn hands_out(&self, indexed: &IndexedMember) -> bool {
        self.handed_out
            .get(&key(&indexed.path, &indexed.member.owner))
            .is_some_and(|kind| {
                indexed.member.kind == MemberKind::Operator
                    || matches!(kind, DeclarationKind::Enum | DeclarationKind::ExtensionType)
            })
    }
}

fn key(path: &Path, name: &str) -> ClassKey {
    ClassKey {
        path: path.to_path_buf(),
        name: name.to_owned(),
    }
}

fn handed_out(
    project: &ScannedProject,
    index: &SymbolIndex,
    exported: &[PublicExportedDeclaration],
    in_application: impl Fn(&Path) -> bool,
) -> BTreeMap<ClassKey, DeclarationKind> {
    if exported.is_empty() {
        return BTreeMap::new();
    }
    let references = project
        .files
        .iter()
        .map(|file| {
            (
                normalize_against(&project.root, &file.path),
                file.references.as_slice(),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut declarations = HashMap::<&str, Vec<_>>::new();
    for indexed in &index.declarations {
        declarations
            .entry(&indexed.declaration.name)
            .or_default()
            .push(indexed);
    }
    let mut pending = exported
        .iter()
        .map(|exported| Span {
            path: &exported.path,
            start_line: exported.declaration.range.start_line,
            end_line: exported.declaration.range.end_line,
        })
        .chain(extension_spans(index))
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    let mut found = BTreeMap::new();
    while let Some(span) = pending.pop() {
        if !seen.insert(span) || in_application(span.path) {
            continue;
        }
        for reference in references_in(&references, span) {
            for target in declarations
                .remove(reference.name.as_str())
                .into_iter()
                .flatten()
            {
                if in_application(&target.path) {
                    continue;
                }
                let declaration = &target.declaration;
                found.insert(key(&target.path, &declaration.name), declaration.kind);
                pending.push(Span {
                    path: &target.path,
                    start_line: declaration.range.start_line,
                    end_line: declaration.range.end_line,
                });
            }
        }
    }
    found
}

fn extension_spans(index: &SymbolIndex) -> impl Iterator<Item = Span<'_>> {
    let named = index
        .declarations
        .iter()
        .filter(|indexed| indexed.declaration.kind == DeclarationKind::Extension)
        .map(|indexed| Span {
            path: &indexed.path,
            start_line: indexed.declaration.range.start_line,
            end_line: indexed.declaration.range.end_line,
        });
    let unnamed = index
        .members
        .iter()
        .filter(|indexed| is_unnamed_extension(&indexed.member.owner))
        .map(|indexed| Span {
            path: &indexed.path,
            start_line: 0,
            end_line: usize::MAX,
        });
    named.chain(unnamed)
}

fn references_in<'a>(
    references: &HashMap<PathBuf, &'a [IdentifierReference]>,
    span: Span<'_>,
) -> &'a [IdentifierReference] {
    let all = references.get(span.path).copied().unwrap_or_default();
    let start = all.partition_point(|reference| reference.location.line < span.start_line);
    let end = all.partition_point(|reference| reference.location.line <= span.end_line);
    &all[start..end]
}
