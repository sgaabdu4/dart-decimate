use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use crate::generated::is_generated_dart_path;
use crate::graph::normalize_against;
use crate::semantic::{
    SEMANTIC_CANDIDATE_CAP, SemanticCompleteness, SemanticDecision, SemanticEvidence,
    SemanticIdentity, SemanticOmissionReason, SemanticReport, SemanticTypeCoupling,
    declaration_identity, member_identity,
};
use crate::{DeclarationKind, ScannedProject};

use super::{
    DuplicateExport, IndexedDeclaration, PrivateTypeLeak, SymbolIndex, UnusedExport, UnusedMember,
};

struct DeclarationLookup<'a> {
    by_decl: HashMap<&'a Path, HashMap<&'a str, Vec<&'a IndexedDeclaration>>>,
    types_by_library: HashMap<&'a Path, HashMap<&'a str, Vec<&'a IndexedDeclaration>>>,
}

impl<'a> DeclarationLookup<'a> {
    fn build(index: &'a SymbolIndex) -> Self {
        let mut by_decl: HashMap<&'a Path, HashMap<&'a str, Vec<&'a IndexedDeclaration>>> =
            HashMap::new();
        let mut types_by_library: HashMap<&'a Path, HashMap<&'a str, Vec<&'a IndexedDeclaration>>> =
            HashMap::new();
        for candidate in &index.declarations {
            by_decl
                .entry(candidate.path.as_path())
                .or_default()
                .entry(candidate.declaration.name.as_str())
                .or_default()
                .push(candidate);
            if is_type_declaration(candidate.declaration.kind) {
                types_by_library
                    .entry(index.library_path(&candidate.path))
                    .or_default()
                    .entry(candidate.declaration.name.as_str())
                    .or_default()
                    .push(candidate);
            }
        }
        Self {
            by_decl,
            types_by_library,
        }
    }

    fn top_level_identity(
        &self,
        project: &ScannedProject,
        index: &SymbolIndex,
        path: &Path,
        kind: DeclarationKind,
        name: &str,
        line: usize,
    ) -> Option<SemanticIdentity> {
        let path = normalize_against(&project.root, path);
        let candidates = self.by_decl.get(path.as_path())?.get(name)?;
        let mut matched = candidates.iter().copied().filter(|candidate| {
            candidate.declaration.kind == kind
                && (line == 0 || candidate.declaration.location.line == line)
        });
        let first = matched.next()?;
        if matched.next().is_some() {
            return None;
        }
        Some(indexed_identity(project, index, first))
    }

    fn library_types(&self, library: &Path, name: &str) -> &[&'a IndexedDeclaration] {
        self.types_by_library
            .get(library)
            .and_then(|by_name| by_name.get(name))
            .map_or(&[], Vec::as_slice)
    }
}

pub(super) fn semantic_report(
    project: &ScannedProject,
    index: &SymbolIndex,
    unused_exports: &[UnusedExport],
    unused_members: &[UnusedMember],
    private_type_leaks: &[PrivateTypeLeak],
    duplicate_exports: &[DuplicateExport],
) -> SemanticReport {
    if project.files.is_empty() {
        return SemanticReport::default();
    }
    let lookup = DeclarationLookup::build(index);
    let mut reasons = project_omission_reasons(project);
    let mut evidence = finding_evidence(
        project,
        index,
        &lookup,
        unused_exports,
        unused_members,
        private_type_leaks,
        duplicate_exports,
    );
    let mut type_couplings = type_couplings(project, index, &lookup, &mut reasons);
    evidence.sort_by(|left, right| {
        (&left.subject, left.decision).cmp(&(&right.subject, right.decision))
    });
    evidence.dedup();
    type_couplings.sort_by(|left, right| {
        (
            &left.source,
            left.line,
            left.column,
            &left.referenced_type,
            &left.target,
        )
            .cmp(&(
                &right.source,
                right.line,
                right.column,
                &right.referenced_type,
                &right.target,
            ))
    });
    type_couplings.dedup();
    bounded_report(evidence, type_couplings, reasons)
}

fn finding_evidence(
    project: &ScannedProject,
    index: &SymbolIndex,
    lookup: &DeclarationLookup<'_>,
    unused_exports: &[UnusedExport],
    unused_members: &[UnusedMember],
    private_type_leaks: &[PrivateTypeLeak],
    duplicate_exports: &[DuplicateExport],
) -> Vec<SemanticEvidence> {
    let mut evidence = Vec::new();
    for unused in unused_exports {
        if let Some(subject) = lookup.top_level_identity(
            project,
            index,
            &unused.path,
            unused.kind,
            &unused.name,
            unused.location.line,
        ) {
            evidence.push(abstained(subject));
        }
    }
    for unused in unused_members {
        let path = normalize_against(&project.root, &unused.path);
        let library = index.library_path(&path);
        evidence.push(abstained(member_identity(
            &project.root,
            library,
            &path,
            &unused.owner,
            member_kind(unused.kind),
            &unused.name,
            unused.location,
        )));
    }
    for leak in private_type_leaks {
        if let Some(subject) = lookup.top_level_identity(
            project,
            index,
            &leak.path,
            leak.declaration_kind,
            &leak.declaration,
            0,
        ) {
            evidence.push(SemanticEvidence {
                subject,
                decision: SemanticDecision::Confirmed,
                reasons: Vec::new(),
            });
        }
    }
    for duplicate in duplicate_exports {
        for declaration in &duplicate.declarations {
            if let Some(subject) = lookup.top_level_identity(
                project,
                index,
                &declaration.path,
                declaration.kind,
                &duplicate.name,
                declaration.location.line,
            ) {
                evidence.push(SemanticEvidence {
                    subject,
                    decision: SemanticDecision::RetainedUnresolved,
                    reasons: vec![SemanticOmissionReason::AmbiguousOwner],
                });
            }
        }
    }
    evidence
}

fn type_couplings(
    project: &ScannedProject,
    index: &SymbolIndex,
    lookup: &DeclarationLookup<'_>,
    reasons: &mut BTreeSet<SemanticOmissionReason>,
) -> Vec<SemanticTypeCoupling> {
    let mut couplings = Vec::new();
    for file in &project.files {
        let path = normalize_against(&project.root, &file.path);
        let library = index.library_path(&path);
        for reference in &file.signature_references {
            let Some(source) = lookup.top_level_identity(
                project,
                index,
                &path,
                reference.declaration_kind,
                &reference.declaration,
                0,
            ) else {
                reasons.insert(SemanticOmissionReason::AmbiguousOwner);
                continue;
            };
            if !index.is_public_export(&path, &reference.declaration) {
                continue;
            }
            let targets = lookup.library_types(library, &reference.name);
            let [target] = targets else {
                if targets.len() > 1 {
                    reasons.insert(SemanticOmissionReason::AmbiguousOwner);
                }
                continue;
            };
            couplings.push(SemanticTypeCoupling {
                source,
                referenced_type: reference.name.clone(),
                target: indexed_identity(project, index, target),
                line: reference.location.line,
                column: reference.location.column,
                decision: SemanticDecision::Confirmed,
            });
        }
    }
    couplings
}

fn project_omission_reasons(project: &ScannedProject) -> BTreeSet<SemanticOmissionReason> {
    let mut reasons = BTreeSet::from([SemanticOmissionReason::UnsupportedSyntax]);
    for file in &project.files {
        let path = normalize_against(&project.root, &file.path);
        if is_generated_dart_path(&path) {
            reasons.insert(SemanticOmissionReason::GeneratedCode);
        }
        if file
            .references
            .iter()
            .any(|reference| matches!(reference.name.as_str(), "dynamic" | "noSuchMethod"))
        {
            reasons.insert(SemanticOmissionReason::DynamicAccess);
        }
        if file.references.iter().any(|reference| {
            matches!(
                reference.name.as_str(),
                "registerFactory"
                    | "registerLazySingleton"
                    | "registerSingleton"
                    | "GetIt"
                    | "getIt"
            )
        }) {
            reasons.insert(SemanticOmissionReason::FrameworkRegistration);
        }
    }
    reasons
}

fn indexed_identity(
    project: &ScannedProject,
    index: &SymbolIndex,
    indexed: &IndexedDeclaration,
) -> SemanticIdentity {
    declaration_identity(
        &project.root,
        index.library_path(&indexed.path),
        &indexed.path,
        &indexed.declaration,
    )
}

fn abstained(subject: SemanticIdentity) -> SemanticEvidence {
    SemanticEvidence {
        subject,
        decision: SemanticDecision::RetainedAbstained,
        reasons: vec![SemanticOmissionReason::UnsupportedSyntax],
    }
}

fn bounded_report(
    mut evidence: Vec<SemanticEvidence>,
    mut type_couplings: Vec<SemanticTypeCoupling>,
    mut reasons: BTreeSet<SemanticOmissionReason>,
) -> SemanticReport {
    let candidate_count = evidence.len().saturating_add(type_couplings.len());
    evidence.truncate(SEMANTIC_CANDIDATE_CAP);
    let remaining = SEMANTIC_CANDIDATE_CAP.saturating_sub(evidence.len());
    type_couplings.truncate(remaining);
    let processed_candidates = evidence.len().saturating_add(type_couplings.len());
    let omitted_candidates = candidate_count.saturating_sub(processed_candidates);
    if omitted_candidates > 0 {
        reasons.insert(SemanticOmissionReason::Capacity);
    }
    SemanticReport {
        completeness: SemanticCompleteness::Partial,
        reasons: reasons.into_iter().collect(),
        candidate_count,
        processed_candidates,
        omitted_candidates,
        capacity: SEMANTIC_CANDIDATE_CAP,
        evidence,
        type_couplings,
    }
}

const fn is_type_declaration(kind: DeclarationKind) -> bool {
    matches!(
        kind,
        DeclarationKind::Class
            | DeclarationKind::Mixin
            | DeclarationKind::ExtensionType
            | DeclarationKind::Enum
            | DeclarationKind::TypeAlias
    )
}

const fn member_kind(kind: crate::MemberKind) -> &'static str {
    match kind {
        crate::MemberKind::EnumConstant => "enum-constant",
        crate::MemberKind::Field => "field",
        crate::MemberKind::Getter => "getter",
        crate::MemberKind::Setter => "setter",
        crate::MemberKind::Method => "method",
        crate::MemberKind::Constructor => "constructor",
        crate::MemberKind::Operator => "operator",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_retains_original_count_and_marks_omitted_tail() {
        let evidence = (0..=SEMANTIC_CANDIDATE_CAP)
            .map(|index| SemanticEvidence {
                subject: SemanticIdentity {
                    library_uri: "lib/api.dart".to_owned(),
                    path: "lib/api.dart".to_owned(),
                    kind: "class".to_owned(),
                    name: format!("Api{index}"),
                    start_line: index + 1,
                    start_column: 0,
                    end_line: index + 1,
                },
                decision: SemanticDecision::RetainedAbstained,
                reasons: vec![SemanticOmissionReason::UnsupportedSyntax],
            })
            .collect();

        let report = bounded_report(
            evidence,
            Vec::new(),
            BTreeSet::from([SemanticOmissionReason::UnsupportedSyntax]),
        );

        assert_eq!(report.candidate_count, SEMANTIC_CANDIDATE_CAP + 1);
        assert_eq!(report.processed_candidates, SEMANTIC_CANDIDATE_CAP);
        assert_eq!(report.omitted_candidates, 1);
        assert!(report.reasons.contains(&SemanticOmissionReason::Capacity));
    }

    #[test]
    fn declaration_lookup_resolves_unique_type_and_reports_ambiguous_owner()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir =
            std::env::temp_dir().join(format!("dart-decimate-decl-lookup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib"))?;
        std::fs::write(dir.join("pubspec.yaml"), "name: sample\n")?;
        std::fs::write(
            dir.join("lib/a.dart"),
            "class UniqueType {}\nclass _Only {}\nclass _Dup {}\nclass _Dup {}\n_Only clearLeak() => _Only();\n_Dup dupLeak() => _Dup();\n",
        )?;
        let project = crate::scan_project(&dir)?;
        let index = SymbolIndex::from_project(&project);
        let lookup = DeclarationLookup::build(&index);
        let file = normalize_against(&project.root, &project.root.join("lib/a.dart"));

        assert!(
            lookup
                .top_level_identity(
                    &project,
                    &index,
                    &file,
                    DeclarationKind::Class,
                    "UniqueType",
                    1
                )
                .is_some()
        );
        assert!(
            lookup
                .top_level_identity(
                    &project,
                    &index,
                    &file,
                    DeclarationKind::Function,
                    "clearLeak",
                    0
                )
                .is_some()
        );
        assert!(
            lookup
                .top_level_identity(
                    &project,
                    &index,
                    &file,
                    DeclarationKind::Function,
                    "dupLeak",
                    0
                )
                .is_some()
        );
        assert!(
            lookup
                .top_level_identity(&project, &index, &file, DeclarationKind::Class, "_Dup", 0)
                .is_none()
        );
        assert_eq!(lookup.library_types(&file, "_Only").len(), 1);
        assert_eq!(lookup.library_types(&file, "_Dup").len(), 2);

        let report = crate::analyze_symbols(&project, None);
        assert!(
            report
                .semantic
                .type_couplings
                .iter()
                .any(|item| item.source.name == "clearLeak" && item.target.name == "_Only")
        );
        assert!(
            !report
                .semantic
                .type_couplings
                .iter()
                .any(|item| item.source.name == "dupLeak")
        );
        assert!(
            report
                .semantic
                .reasons
                .contains(&SemanticOmissionReason::AmbiguousOwner)
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
