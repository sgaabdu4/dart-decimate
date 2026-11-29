use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ScannedProject;
use crate::extract::DOT_SHORTHAND_QUALIFIER;
use crate::graph::normalize_against;

use super::{
    IndexedDeclaration, IndexedMember, IndexedReference, SymbolIndex,
    extend_generated_provider_owner_references, extend_implicit_extension_references, is_private,
    library_by_path, public_exported_declarations,
};

pub(super) struct ReachableCounts<'a> {
    by_name: HashMap<&'a str, usize>,
    by_qualified: HashMap<(&'a str, &'a str), usize>,
    by_library: HashMap<(&'a str, &'a Path), usize>,
    declarations_per_line: HashMap<(&'a Path, usize), usize>,
}

impl ReachableCounts<'_> {
    pub(super) fn reference_count(&self, name: &str) -> usize {
        self.by_name.get(name).copied().unwrap_or(0)
    }

    pub(super) fn qualified_reference_count(&self, owner: &str, name: &str) -> usize {
        self.by_qualified.get(&(owner, name)).copied().unwrap_or(0)
    }

    pub(super) fn dot_shorthand_reference_count(&self, name: &str) -> usize {
        self.qualified_reference_count(DOT_SHORTHAND_QUALIFIER, name)
    }

    pub(super) fn private_library_reference_count(&self, name: &str, library: &Path) -> usize {
        self.by_library.get(&(name, library)).copied().unwrap_or(0)
    }

    pub(super) fn declarations_on_line(&self, path: &Path, line: usize) -> usize {
        self.declarations_per_line
            .get(&(path, line))
            .copied()
            .unwrap_or(0)
    }
}

impl SymbolIndex {
    /// Build a symbol index from parsed Dart files.
    #[must_use]
    pub fn from_project(project: &ScannedProject) -> Self {
        let mut declarations = Vec::new();
        let mut members = Vec::new();
        let mut references_by_name = BTreeMap::<String, Vec<IndexedReference>>::new();
        let mut qualified_references_by_name =
            BTreeMap::<(String, String), Vec<IndexedReference>>::new();
        let library_by_path = library_by_path(project);
        let public_exported_declarations = public_exported_declarations(project);
        let public_exports = public_exported_declarations
            .iter()
            .map(|exported| (exported.path.clone(), exported.declaration.name.clone()))
            .collect();

        for file in &project.files {
            let path = normalize_against(&project.root, &file.path);
            declarations.extend(file.declarations.iter().cloned().map(|declaration| {
                IndexedDeclaration {
                    path: path.clone(),
                    declaration,
                }
            }));
            members.extend(file.members.iter().cloned().map(|member| IndexedMember {
                path: path.clone(),
                member,
            }));
            for reference in &file.references {
                let indexed = IndexedReference { path: path.clone() };
                references_by_name
                    .entry(reference.name.clone())
                    .or_default()
                    .push(indexed.clone());
                if let Some(qualifier) = &reference.qualifier {
                    qualified_references_by_name
                        .entry((qualifier.clone(), reference.name.clone()))
                        .or_default()
                        .push(indexed);
                }
            }
        }
        extend_generated_provider_owner_references(&mut references_by_name, &declarations);
        extend_implicit_extension_references(
            &mut references_by_name,
            &declarations,
            &members,
            &library_by_path,
            &public_exported_declarations,
            project,
        );

        Self {
            declarations,
            members,
            references_by_name,
            qualified_references_by_name,
            library_by_path,
            public_exports,
            public_exported_declarations,
        }
    }

    pub(super) fn reachable_counts<'a>(
        &'a self,
        reachable_files: &BTreeSet<PathBuf>,
    ) -> ReachableCounts<'a> {
        let reachable = reachable_files
            .iter()
            .map(PathBuf::as_path)
            .collect::<HashSet<_>>();
        let mut by_name = HashMap::with_capacity(self.references_by_name.len());
        let mut by_library = HashMap::new();
        for (name, references) in &self.references_by_name {
            let private = is_private(name);
            let mut total = 0usize;
            for reference in references {
                if reachable.contains(reference.path.as_path()) {
                    total += 1;
                    if private {
                        *by_library
                            .entry((name.as_str(), self.library_path(&reference.path)))
                            .or_insert(0) += 1;
                    }
                }
            }
            if total > 0 {
                by_name.insert(name.as_str(), total);
            }
        }
        let mut by_qualified = HashMap::new();
        for ((qualifier, name), references) in &self.qualified_references_by_name {
            let count = references
                .iter()
                .filter(|reference| reachable.contains(reference.path.as_path()))
                .count();
            if count > 0 {
                by_qualified.insert((qualifier.as_str(), name.as_str()), count);
            }
        }
        let mut declarations_per_line = HashMap::with_capacity(self.declarations.len());
        for declaration in &self.declarations {
            *declarations_per_line
                .entry((
                    declaration.path.as_path(),
                    declaration.declaration.location.line,
                ))
                .or_insert(0) += 1;
        }
        ReachableCounts {
            by_name,
            by_qualified,
            by_library,
            declarations_per_line,
        }
    }

    pub(super) fn library_path<'a>(&'a self, path: &'a Path) -> &'a Path {
        self.library_by_path
            .get(path)
            .map_or(path, std::path::PathBuf::as_path)
    }

    pub(super) fn is_public_export(&self, path: &Path, name: &str) -> bool {
        self.public_exports
            .contains(&(path.to_path_buf(), name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan_project;

    #[test]
    fn reachable_counts_match_reachable_public_private_and_qualified_refs()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "dart-decimate-reachable-counts-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib"))?;
        std::fs::write(dir.join("pubspec.yaml"), "name: sample\n")?;
        std::fs::write(
            dir.join("lib/a.dart"),
            "enum Kind { first }\nvoid _secret() {}\nvoid shared() { _secret(); final a = Kind.first; final Kind b = .first; }\n",
        )?;
        std::fs::write(
            dir.join("lib/b.dart"),
            "import 'a.dart';\nvoid _secret() {}\nvoid callB() { shared(); _secret(); }\n",
        )?;
        std::fs::write(
            dir.join("lib/dead.dart"),
            "import 'a.dart';\nvoid _secret() {}\nvoid unused() { shared(); _secret(); final c = Kind.first; }\n",
        )?;

        let project = scan_project(&dir)?;
        let index = SymbolIndex::from_project(&project);
        let lib_a = normalize_against(&project.root, &project.root.join("lib/a.dart"));
        let lib_b = normalize_against(&project.root, &project.root.join("lib/b.dart"));
        let dead = normalize_against(&project.root, &project.root.join("lib/dead.dart"));
        let reachable = BTreeSet::from([lib_a.clone(), lib_b.clone()]);
        let counts = index.reachable_counts(&reachable);

        assert_eq!(counts.reference_count("shared"), 1);
        assert_eq!(counts.reference_count("missing"), 0);
        assert_eq!(counts.qualified_reference_count("Kind", "first"), 1);
        assert_eq!(counts.dot_shorthand_reference_count("first"), 1);
        assert_eq!(counts.private_library_reference_count("_secret", &lib_a), 1);
        assert_eq!(counts.private_library_reference_count("_secret", &lib_b), 1);
        assert_eq!(counts.private_library_reference_count("_secret", &dead), 0);
        assert_eq!(counts.declarations_on_line(&lib_a, 1), 1);
        assert_eq!(counts.declarations_on_line(&lib_a, 99), 0);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
