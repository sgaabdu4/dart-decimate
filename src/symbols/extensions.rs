use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::graph::normalize_against;
use crate::{
    DartCombinatorKind, DeclarationKind, DependencyKind, MemberDeclaration, MemberKind,
    ScannedProject,
};

use super::{IndexedDeclaration, IndexedMember, IndexedReference, PublicExportedDeclaration};

pub(super) fn extend_implicit_extension_references(
    references_by_name: &mut BTreeMap<String, Vec<IndexedReference>>,
    declarations: &[IndexedDeclaration],
    members: &[IndexedMember],
    library_by_path: &BTreeMap<PathBuf, PathBuf>,
    public_exports: &[PublicExportedDeclaration],
    project: &ScannedProject,
) {
    let dependencies = project.graph.dependencies();
    let mut imports_by_source = BTreeMap::<&PathBuf, Vec<&crate::ResolvedDependency>>::new();
    for dependency in dependencies
        .iter()
        .filter(|dependency| dependency.kind == DependencyKind::Import)
    {
        imports_by_source
            .entry(&dependency.from_path)
            .or_default()
            .push(dependency);
    }
    let mut extension_members = BTreeMap::<(&PathBuf, &String), Vec<&MemberDeclaration>>::new();
    for member in members {
        extension_members
            .entry((&member.path, &member.member.owner))
            .or_default()
            .push(&member.member);
    }
    let operator_references = operator_references(project);
    for declaration in declarations
        .iter()
        .filter(|declaration| declaration.declaration.kind == DeclarationKind::Extension)
    {
        let entry_paths = public_exports
            .iter()
            .filter(|exported| {
                exported.path == declaration.path
                    && exported.declaration.name == declaration.declaration.name
            })
            .map(|exported| exported.entry_path.clone())
            .chain(std::iter::once(declaration.path.clone()))
            .collect::<BTreeSet<_>>();
        let implicit_references = extension_members
            .get(&(&declaration.path, &declaration.declaration.name))
            .into_iter()
            .flatten()
            .flat_map(|member| match (member.kind, member.name.as_str()) {
                (MemberKind::Operator, symbol) => operator_references
                    .get(symbol)
                    .into_iter()
                    .flatten()
                    .filter(|(reference, count)| {
                        reference.path != declaration.path
                            || *count > uses_in_own_body(project, declaration, member)
                    })
                    .map(|(reference, _)| reference.clone())
                    .collect(),
                (MemberKind::Method, "call") => vec![IndexedReference {
                    path: declaration.path.clone(),
                }],
                (_, name) => references_by_name.get(name).cloned().unwrap_or_default(),
            })
            .filter(|reference| {
                extension_visible_from(
                    reference,
                    declaration,
                    &entry_paths,
                    library_by_path,
                    &imports_by_source,
                )
            })
            .collect::<Vec<_>>();
        if implicit_references.is_empty() {
            continue;
        }

        references_by_name
            .entry(declaration.declaration.name.clone())
            .or_default()
            .extend(implicit_references);
    }
}

fn operator_references(
    project: &ScannedProject,
) -> BTreeMap<&'static str, Vec<(IndexedReference, usize)>> {
    let mut references = BTreeMap::<_, Vec<_>>::new();
    for file in &project.files {
        if file.uses.operators.is_empty() {
            continue;
        }
        let reference = IndexedReference {
            path: normalize_against(&project.root, &file.path),
        };
        for (symbol, count) in &file.uses.operators {
            references
                .entry(*symbol)
                .or_default()
                .push((reference.clone(), *count));
        }
    }
    references
}

fn uses_in_own_body(
    project: &ScannedProject,
    declaration: &IndexedDeclaration,
    member: &MemberDeclaration,
) -> usize {
    project
        .files
        .iter()
        .filter(|file| normalize_against(&project.root, &file.path) == declaration.path)
        .flat_map(|file| &file.uses.operators_in_own_body)
        .filter(|(location, _)| *location == member.location)
        .map(|(_, count)| count)
        .sum()
}

fn extension_visible_from(
    reference: &IndexedReference,
    declaration: &IndexedDeclaration,
    entry_paths: &BTreeSet<PathBuf>,
    library_by_path: &BTreeMap<PathBuf, PathBuf>,
    imports_by_source: &BTreeMap<&PathBuf, Vec<&crate::ResolvedDependency>>,
) -> bool {
    let reference_library = library_by_path
        .get(&reference.path)
        .unwrap_or(&reference.path);
    let declaration_library = library_by_path
        .get(&declaration.path)
        .unwrap_or(&declaration.path);
    if reference_library == declaration_library {
        return true;
    }

    imports_by_source
        .get(&reference.path)
        .is_some_and(|imports| {
            imports.iter().any(|dependency| {
                entry_paths.contains(&dependency.to_path)
                    && dependency.visibility.prefix.is_none()
                    && dependency.visibility.combinators.iter().all(|combinator| {
                        match combinator.kind {
                            DartCombinatorKind::Show => {
                                combinator.names.contains(&declaration.declaration.name)
                            }
                            DartCombinatorKind::Hide => {
                                !combinator.names.contains(&declaration.declaration.name)
                            }
                        }
                    })
            })
        })
}
