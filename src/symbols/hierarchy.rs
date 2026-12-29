use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::graph::normalize_against;
use crate::outside::{OutsideTypes, SharedLoader};
use crate::package_map::find_package_config;
use crate::widgets::resolution::{ClassKey, DeclarationResolver, Resolution};
use crate::{MemberKind, ScannedProject};

use super::{PublicApi, SymbolIndex, nearest_package, reachable_missing_files};

pub(super) struct HierarchyClass {
    pub(super) extended: BTreeSet<ClassKey>,
    pub(super) mixed: BTreeSet<ClassKey>,
    pub(super) implemented: BTreeSet<ClassKey>,
    unread_extended: BTreeSet<String>,
    unread_interface: BTreeSet<String>,
}

#[derive(Default)]
struct DeclaredNames {
    all: BTreeSet<String>,
    without_body: BTreeSet<String>,
}

#[derive(Default)]
pub(super) struct InterfaceSkips {
    whole_classes: BTreeSet<ClassKey>,
    named_members: BTreeMap<ClassKey, BTreeSet<String>>,
    pub(super) unread_names: BTreeSet<String>,
    pub(super) unread_packages: BTreeSet<PathBuf>,
    pub(super) missing_imports: BTreeMap<PathBuf, bool>,
    pub(super) config_gaps: BTreeSet<PathBuf>,
}

struct PackageRoots {
    root: PathBuf,
}

impl PackageRoots {
    fn new(project: &ScannedProject) -> Self {
        Self {
            root: project.root.clone(),
        }
    }

    fn of(&self, path: &Path) -> PathBuf {
        nearest_package(path, &self.root)
    }
}

impl InterfaceSkips {
    pub(super) fn protects(&self, class: &ClassKey, member: &str) -> bool {
        self.whole_classes.contains(class)
            || self
                .named_members
                .get(class)
                .is_some_and(|names| names.contains(member))
    }
}

struct Hierarchy {
    classes: BTreeMap<ClassKey, HierarchyClass>,
    member_names: BTreeMap<ClassKey, DeclaredNames>,
    outside: BTreeSet<ClassKey>,
    config_gaps: BTreeSet<PathBuf>,
}

struct LinkResolver<'a> {
    resolver: &'a DeclarationResolver,
    outside: &'a mut OutsideTypes,
    path: &'a Path,
    library: &'a Path,
    imports: &'a [crate::DartImport],
    exports: &'a BTreeMap<PathBuf, &'a [crate::DartExport]>,
    reached: Option<Vec<crate::DartImport>>,
}

impl LinkResolver<'_> {
    fn imports_with_project_exports(&mut self) -> &[crate::DartImport] {
        self.reached.get_or_insert_with(|| {
            let mut directives = BTreeMap::<(PathBuf, usize, usize), usize>::new();
            let mut all = self.imports.to_vec();
            for reach in self.resolver.export_reach(self.path) {
                for export in self.exports.get(&reach.file).copied().into_iter().flatten() {
                    if !(export.uri.starts_with("package:") || export.uri.starts_with("dart:")) {
                        continue;
                    }
                    let next = directives.len();
                    let serial = *directives
                        .entry((
                            reach.file.clone(),
                            export.location.line,
                            export.location.column,
                        ))
                        .or_insert(next);
                    let mut combinators = reach.combinators.clone();
                    combinators.extend(export.combinators.iter().cloned());
                    all.push(crate::DartImport {
                        uri: export.uri.clone(),
                        condition: export.condition.clone(),
                        prefix: reach.prefix.clone(),
                        deferred: false,
                        combinators,
                        location: crate::Location {
                            line: usize::MAX - serial,
                            column: 0,
                        },
                    });
                }
            }
            all
        })
    }

    fn resolve_all(&mut self, names: &[String]) -> (BTreeSet<ClassKey>, BTreeSet<String>) {
        let mut found = BTreeSet::new();
        let mut unread = BTreeSet::new();
        for name in names {
            match self.resolver.resolve_detailed(self.path, name) {
                Resolution::Found(classes) if !classes.is_empty() => found.extend(classes),
                Resolution::Absent => {
                    let imports = self.imports_with_project_exports().to_vec();
                    match self.outside.link(self.library, &imports, name, false) {
                        Some(class) => {
                            found.insert(class);
                        }
                        None => {
                            unread.insert(name.clone());
                        }
                    }
                }
                Resolution::Found(_) | Resolution::Unknown => {
                    unread.insert(name.clone());
                }
            }
        }
        (found, unread)
    }

    fn hierarchy_class(&mut self, class: &crate::ClassSupertypes) -> HierarchyClass {
        let superclasses = class
            .names
            .iter()
            .chain(&class.constraints)
            .filter(|name| !matches!(name.as_str(), "Object" | "core.Object"))
            .cloned()
            .collect::<Vec<_>>();
        let (extended, unread_extended) = self.resolve_all(&superclasses);
        let (mixed, mut unread_interface) = self.resolve_all(&class.mixins);
        let (implemented, unread_implemented) = self.resolve_all(&class.implemented);
        unread_interface.extend(unread_implemented);
        HierarchyClass {
            extended,
            mixed,
            implemented,
            unread_extended,
            unread_interface,
        }
    }
}

fn scanned_files(project: &ScannedProject) -> std::rc::Rc<BTreeSet<PathBuf>> {
    std::rc::Rc::new(
        project
            .files
            .iter()
            .map(|file| normalize_against(&project.root, &file.path))
            .collect(),
    )
}

fn directives_by_path<T>(
    project: &ScannedProject,
    directives: impl Fn(&crate::DartFile) -> &[T],
) -> BTreeMap<PathBuf, &[T]> {
    project
        .files
        .iter()
        .map(|file| {
            (
                normalize_against(&project.root, &file.path),
                directives(file),
            )
        })
        .collect()
}

fn class_hierarchy(project: &ScannedProject, index: &SymbolIndex) -> Hierarchy {
    let resolver = DeclarationResolver::new(
        project,
        index.declarations.iter().map(|indexed| ClassKey {
            path: indexed.path.clone(),
            name: indexed.declaration.name.clone(),
        }),
    );
    let imports_by_path = directives_by_path(project, |file| file.imports.as_slice());
    let exports_by_path = directives_by_path(project, |file| file.exports.as_slice());
    let roots = PackageRoots::new(project);
    let mut outsides = BTreeMap::<PathBuf, OutsideTypes>::new();
    let loader = SharedLoader::default();
    let scanned = scanned_files(project);
    let mut classes = BTreeMap::<ClassKey, HierarchyClass>::new();
    let mut member_names = BTreeMap::<ClassKey, DeclaredNames>::new();
    for file in &project.files {
        let path = normalize_against(&project.root, &file.path);
        for member in &file.members {
            let declared = member_names
                .entry(ClassKey {
                    path: path.clone(),
                    name: member.owner.clone(),
                })
                .or_default();
            declared.all.insert(member.name.clone());
            if !member.has_body {
                declared.without_body.insert(member.name.clone());
            }
        }
        let library = index.library_path(&path).to_path_buf();
        let config = find_package_config(&roots.of(&path));
        let reader_root = config
            .as_deref()
            .and_then(|config| config.parent()?.parent())
            .map_or_else(|| project.root.clone(), Path::to_path_buf);
        let mut links = LinkResolver {
            resolver: &resolver,
            outside: outsides
                .entry(config.clone().unwrap_or_else(|| project.root.clone()))
                .or_insert_with(|| {
                    OutsideTypes::with_loader(&reader_root, loader.clone(), &scanned)
                }),
            path: &path,
            library: &library,
            imports: imports_by_path.get(&library).copied().unwrap_or_default(),
            exports: &exports_by_path,
            reached: None,
        };
        for class in &file.class_supertypes {
            let key = ClassKey {
                path: path.clone(),
                name: class.owner.clone(),
            };
            classes.insert(key, links.hierarchy_class(class));
        }
    }
    let mut outside_keys = BTreeSet::new();
    for (key, class) in outsides.values_mut().flat_map(OutsideTypes::expand) {
        if scanned.contains(&key.path) {
            continue;
        }
        outside_keys.insert(key.clone());
        member_names.insert(
            key.clone(),
            DeclaredNames {
                all: class.names,
                without_body: BTreeSet::new(),
            },
        );
        classes.insert(
            key,
            HierarchyClass {
                extended: class.extended,
                mixed: class.mixed,
                implemented: class.implemented,
                unread_extended: class.unread_extended,
                unread_interface: class.unread_interface,
            },
        );
    }
    let config_gaps = config_gaps(&outsides);
    Hierarchy {
        classes,
        member_names,
        outside: outside_keys,
        config_gaps,
    }
}

fn config_gaps(outsides: &BTreeMap<PathBuf, OutsideTypes>) -> BTreeSet<PathBuf> {
    outsides
        .iter()
        .filter(|(_, outside)| outside.has_package_config_gaps())
        .map(|(config, _)| config.clone())
        .collect()
}

fn reached_interfaces(
    class: &HierarchyClass,
    classes: &BTreeMap<ClassKey, HierarchyClass>,
) -> (BTreeMap<ClassKey, bool>, BTreeSet<String>) {
    let mut reached = BTreeMap::<ClassKey, bool>::new();
    let mut open = class.unread_interface.clone();
    let mut pending = class
        .mixed
        .iter()
        .map(|mixin| (mixin.clone(), false))
        .chain(
            class
                .implemented
                .iter()
                .map(|interface| (interface.clone(), true)),
        )
        .collect::<Vec<_>>();
    if !class.mixed.is_empty() {
        open.extend(class.unread_extended.iter().cloned());
        pending.extend(class.extended.iter().map(|parent| (parent.clone(), false)));
    }
    while let Some((reached_class, duty)) = pending.pop() {
        if reached
            .get(&reached_class)
            .is_some_and(|known| *known || !duty)
        {
            continue;
        }
        reached.insert(reached_class.clone(), duty);
        if let Some(parent) = classes.get(&reached_class) {
            open.extend(parent.unread_extended.iter().cloned());
            open.extend(parent.unread_interface.iter().cloned());
            pending.extend(
                parent
                    .extended
                    .iter()
                    .chain(&parent.mixed)
                    .map(|supertype| (supertype.clone(), duty))
                    .chain(
                        parent
                            .implemented
                            .iter()
                            .map(|interface| (interface.clone(), true)),
                    ),
            );
        }
    }
    (reached, open)
}

fn checkable_classes(index: &SymbolIndex) -> BTreeSet<ClassKey> {
    index
        .members
        .iter()
        .filter(|indexed| {
            matches!(
                indexed.member.kind,
                MemberKind::Field
                    | MemberKind::Getter
                    | MemberKind::Setter
                    | MemberKind::Method
                    | MemberKind::Operator
            )
        })
        .map(|indexed| ClassKey {
            path: indexed.path.clone(),
            name: indexed.member.owner.clone(),
        })
        .collect()
}

pub(super) fn interface_skips(
    project: &ScannedProject,
    index: &SymbolIndex,
    public_api: &mut PublicApi,
) -> InterfaceSkips {
    let Hierarchy {
        classes,
        member_names,
        outside,
        config_gaps,
    } = class_hierarchy(project, index);
    let checkable = checkable_classes(index);
    let roots = PackageRoots::new(project);
    let mut unread_libraries = BTreeSet::<PathBuf>::new();
    let mut skips = InterfaceSkips {
        config_gaps,
        ..InterfaceSkips::default()
    };
    for (class_key, class) in &classes {
        let (reached, open) = reached_interfaces(class, &classes);
        if reached.is_empty() && open.is_empty() {
            continue;
        }
        let mut ancestors = BTreeSet::new();
        let mut pending = class
            .extended
            .iter()
            .chain(&class.mixed)
            .cloned()
            .collect::<Vec<_>>();
        while let Some(ancestor) = pending.pop() {
            if ancestors.insert(ancestor.clone())
                && let Some(parent) = classes.get(&ancestor)
            {
                pending.extend(parent.extended.iter().chain(&parent.mixed).cloned());
            }
        }
        if !open.is_empty() {
            if ancestors
                .iter()
                .any(|ancestor| checkable.contains(ancestor))
            {
                skips.unread_names.extend(open);
                skips.unread_packages.insert(roots.of(&class_key.path));
                unread_libraries.insert(index.library_path(&class_key.path).to_path_buf());
            }
            skips.whole_classes.extend(ancestors);
            continue;
        }
        for ancestor in &ancestors {
            let ancestor_is_reached = reached.contains_key(ancestor);
            let names = reached
                .iter()
                .filter(|(reached_class, _)| *reached_class != ancestor)
                .filter_map(|(reached_class, duty)| {
                    member_names.get(reached_class).map(|declared| {
                        if *duty || !ancestor_is_reached || outside.contains(reached_class) {
                            &declared.all
                        } else {
                            &declared.without_body
                        }
                    })
                })
                .flatten()
                .cloned()
                .collect::<BTreeSet<_>>();
            skips
                .named_members
                .entry(ancestor.clone())
                .or_default()
                .extend(names);
        }
    }
    for (key, class) in &classes {
        if outside.contains(key) {
            continue;
        }
        let (names, unread) = inherited(class, &classes, &member_names);
        if unread.is_empty() {
            skips
                .named_members
                .entry(key.clone())
                .or_default()
                .extend(names);
        } else {
            if checkable.contains(key) {
                skips.unread_names.extend(unread);
                skips.unread_packages.insert(roots.of(&key.path));
                unread_libraries.insert(index.library_path(&key.path).to_path_buf());
            }
            skips.whole_classes.insert(key.clone());
        }
    }
    skips.missing_imports = reachable_missing_files(project, &unread_libraries);
    public_api.follow_supertypes(&classes);
    skips
}

fn inherited(
    class: &HierarchyClass,
    classes: &BTreeMap<ClassKey, HierarchyClass>,
    member_names: &BTreeMap<ClassKey, DeclaredNames>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut names = BTreeSet::new();
    let mut unread = class
        .unread_extended
        .iter()
        .chain(&class.unread_interface)
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    let mut pending = class
        .extended
        .iter()
        .chain(&class.mixed)
        .chain(&class.implemented)
        .cloned()
        .collect::<Vec<_>>();
    while let Some(ancestor) = pending.pop() {
        if !seen.insert(ancestor.clone()) {
            continue;
        }
        if let Some(declared) = member_names.get(&ancestor) {
            names.extend(declared.all.iter().cloned());
        }
        if let Some(parent) = classes.get(&ancestor) {
            unread.extend(parent.unread_extended.iter().cloned());
            unread.extend(parent.unread_interface.iter().cloned());
            pending.extend(
                parent
                    .extended
                    .iter()
                    .chain(&parent.mixed)
                    .chain(&parent.implemented)
                    .cloned(),
            );
        }
    }
    (names, unread)
}
