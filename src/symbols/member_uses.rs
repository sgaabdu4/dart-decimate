use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::extract::names_a_type;
use crate::graph::normalize_against;
use crate::{ConstructorForm, Location, ScannedProject};

use super::{IndexedMember, ReachableCounts, SymbolIndex, is_private};

const TWEEN_OPERATORS: &[&str] = &["+", "-", "*"];

pub(super) struct ReachableMemberUses<'a> {
    operators: HashMap<&'static str, usize>,
    operators_in_own_body: HashMap<(PathBuf, usize, usize), usize>,
    constructed: HashSet<&'a str>,
    libraries_calling_underscore: HashSet<PathBuf>,
    constructors: HashMap<(&'a Path, &'a str), Vec<&'a IndexedMember>>,
}

impl<'a> ReachableMemberUses<'a> {
    pub(super) fn new(
        project: &'a ScannedProject,
        index: &'a SymbolIndex,
        reachable_files: &BTreeSet<PathBuf>,
    ) -> Self {
        let mut uses = Self {
            operators: HashMap::new(),
            operators_in_own_body: HashMap::new(),
            constructed: HashSet::new(),
            libraries_calling_underscore: HashSet::new(),
            constructors: HashMap::new(),
        };
        for file in &project.files {
            let path = normalize_against(&project.root, &file.path);
            if !reachable_files.contains(&path) {
                continue;
            }
            for (symbol, count) in &file.uses.operators {
                *uses.operators.entry(symbol).or_insert(0) += count;
            }
            for (Location { line, column }, count) in &file.uses.operators_in_own_body {
                uses.operators_in_own_body
                    .insert((path.clone(), *line, *column), *count);
            }
            uses.constructed
                .extend(file.uses.constructed.iter().map(String::as_str));
            if file.uses.constructed.contains("_") {
                uses.libraries_calling_underscore
                    .insert(index.library_path(&path).to_path_buf());
            }
        }
        for indexed in &index.members {
            if indexed.member.constructor.is_some() {
                uses.constructors
                    .entry((&indexed.path, &indexed.member.owner))
                    .or_default()
                    .push(indexed);
            }
        }
        uses
    }

    pub(super) fn operator_count(
        &self,
        counts: &ReachableCounts<'_>,
        indexed: &IndexedMember,
    ) -> usize {
        let symbol = indexed.member.name.as_str();
        let Location { line, column } = indexed.member.location;
        let everywhere = self.operators.get(symbol).copied().unwrap_or(0);
        let own = self
            .operators_in_own_body
            .get(&(indexed.path.clone(), line, column))
            .copied()
            .unwrap_or(0);
        let through_tween = if TWEEN_OPERATORS.contains(&symbol) {
            counts.reference_count("Tween") + usize::from(self.constructed.contains("new"))
        } else {
            0
        };
        everywhere.saturating_sub(own) + through_tween
    }

    pub(super) fn constructor_count(
        &self,
        index: &SymbolIndex,
        counts: &ReachableCounts<'_>,
        indexed: &IndexedMember,
    ) -> usize {
        let (owner, name) = (&indexed.member.owner, &indexed.member.name);
        if is_unnamed_constructor(indexed) {
            let unclear = !names_a_type(owner)
                || self.constructed.contains("new")
                || self.constructed.contains(owner.as_str());
            return usize::from(unclear);
        }
        let library = index.library_path(&indexed.path);
        if name == "_" {
            usize::from(self.libraries_calling_underscore.contains(library))
        } else if is_private(name) {
            counts.private_library_reference_count(name, library)
        } else {
            counts.reference_count(name)
        }
    }

    pub(super) fn class_needs_constructor(
        &self,
        index: &SymbolIndex,
        counts: &ReachableCounts<'_>,
        indexed: &IndexedMember,
    ) -> bool {
        let form = indexed.member.constructor;
        if form == Some(ConstructorForm::Secondary) {
            return false;
        }
        !self
            .constructors
            .get(&(indexed.path.as_path(), indexed.member.owner.as_str()))
            .into_iter()
            .flatten()
            .filter(|other| {
                form == Some(ConstructorForm::Factory)
                    || other.member.constructor == Some(ConstructorForm::Generative)
            })
            .any(|other| self.constructor_count(index, counts, other) > 0)
    }
}

pub(super) fn is_unnamed_constructor(indexed: &IndexedMember) -> bool {
    indexed.member.constructor.is_some()
        && (indexed.member.name == indexed.member.owner || indexed.member.name == "new")
}
