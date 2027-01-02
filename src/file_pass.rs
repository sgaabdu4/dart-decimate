//! The one pass over the files of a project: each file is read and parsed once, every analysis
//! that wants it reads the same tree, and the tree is dropped before the next file.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;

use crate::ScannedProject;
use crate::dart_parser::{ParsedDart, parse_dart_source_lossy, strict_accepts};
use crate::graph::normalize_against;
use crate::health::{self, FunctionMetrics, HealthError};
use crate::security::{self, DetectionResult, SecurityError, SecurityScan};
use crate::widgets::{self, WidgetAnalysisError, WidgetFileFacts};

/// The analyses that read files in this pass.
#[derive(Default)]
pub(crate) struct Readers<'a> {
    pub(crate) health: bool,
    /// The files the widget analysis covers; empty when it does not run.
    pub(crate) widgets: BTreeSet<PathBuf>,
    pub(crate) security: Option<&'a SecurityScan>,
}

/// What each analysis read, each list in the order of the project files.
#[derive(Default)]
pub(crate) struct Reads {
    pub(crate) health: Vec<HealthRead>,
    pub(crate) widgets: Vec<Result<Arc<WidgetFileFacts>, WidgetAnalysisError>>,
    pub(crate) security: Vec<(PathBuf, Result<DetectionResult, SecurityError>)>,
}

/// One file as the health analysis reads it.
pub(crate) enum HealthRead {
    /// A file whose functions are measured, with its facts when it is a widget file too.
    Measured {
        path: PathBuf,
        read: Result<(Vec<FunctionMetrics>, Option<Arc<WidgetFileFacts>>), HealthError>,
    },
    /// A widget file whose functions are not measured, such as one under `__tests__`.
    FactsOnly {
        path: PathBuf,
        read: Result<Arc<WidgetFileFacts>, HealthError>,
    },
}

#[derive(Default)]
struct FileRead {
    health: Option<HealthRead>,
    widgets: Option<Result<Arc<WidgetFileFacts>, WidgetAnalysisError>>,
    security: Option<(PathBuf, Result<DetectionResult, SecurityError>)>,
}

/// What the readers want from one file.
struct Wanted<'a> {
    functions: bool,
    health_facts: bool,
    widgets: bool,
    security: Option<&'a SecurityScan>,
}

impl Wanted<'_> {
    const fn health(&self) -> bool {
        self.functions || self.health_facts
    }
}

/// Reads and parses each file that a reader wants, once. A file that none wants is never read.
pub(crate) fn read_files(project: &ScannedProject, readers: &Readers<'_>) -> Reads {
    let files = project
        .files
        .par_iter()
        .filter_map(|file| {
            let path = normalize_against(&project.root, &file.path);
            if !path.starts_with(&project.root) {
                return None;
            }
            let wanted = Wanted {
                functions: readers.health && !health::is_ignored_path(&path),
                health_facts: readers.health && widgets::is_widget_analysis_path(&path),
                widgets: readers.widgets.contains(&path),
                security: readers
                    .security
                    .filter(|_| !security::is_ignored_path(&path)),
            };
            (wanted.health() || wanted.widgets || wanted.security.is_some())
                .then(|| read_file(path, &wanted))
        })
        .collect::<Vec<_>>();

    let mut reads = Reads::default();
    for file in files {
        reads.health.extend(file.health);
        reads.widgets.extend(file.widgets);
        reads.security.extend(file.security);
    }
    reads
}

fn read_file(path: PathBuf, wanted: &Wanted<'_>) -> FileRead {
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => return unread_file(&path, wanted, &error),
    };
    let parsed = parse_dart_source_lossy(&path, &source);
    let tree = parsed.as_ref().ok();
    // The widget analysis takes a strict parse only; the lossy one is it when strict accepts it.
    let accepted = tree.is_some_and(|tree| strict_accepts(tree, &source));
    let shared_widgets = wanted.widgets && accepted;
    let facts = tree
        .filter(|_| wanted.health_facts || shared_widgets)
        .map(|tree| facts_of(&path, tree, shared_widgets));
    let widgets = wanted.widgets.then(|| match &facts {
        Some(facts) if accepted => Ok(Arc::clone(facts)),
        _ => widgets::parse_tree(&path, &source).map(|strict| facts_of(&path, &strict, true)),
    });
    let security = wanted
        .security
        .map(|scan| (path.clone(), Ok(scan.detect(&path, &source, tree))));
    let health = wanted.health().then(|| {
        let read = parsed
            .map(|tree| {
                let functions = if wanted.functions {
                    health::file_functions(&path, tree.tree().root_node(), tree.source())
                } else {
                    Vec::new()
                };
                (functions, facts.filter(|_| wanted.health_facts))
            })
            .map_err(health::health_parse_error);
        health_read(path, wanted.functions, read)
    });
    FileRead {
        health,
        widgets,
        security,
    }
}

fn facts_of(path: &Path, tree: &ParsedDart<'_>, with_findings: bool) -> Arc<WidgetFileFacts> {
    Arc::new(widgets::widget_file_facts(
        path,
        tree.tree().root_node(),
        tree.source(),
        with_findings,
    ))
}

/// A file that cannot be read fails each reader that wants it.
fn unread_file(path: &Path, wanted: &Wanted<'_>, error: &io::Error) -> FileRead {
    let copy = || {
        error.raw_os_error().map_or_else(
            || io::Error::new(error.kind(), error.to_string()),
            io::Error::from_raw_os_error,
        )
    };
    FileRead {
        health: wanted.health().then(|| {
            let failed = HealthError::ReadFile {
                path: path.to_path_buf(),
                source: copy(),
            };
            health_read(path.to_path_buf(), wanted.functions, Err(failed))
        }),
        widgets: wanted.widgets.then(|| {
            Err(WidgetAnalysisError::ReadFile {
                path: path.to_path_buf(),
                source: copy(),
            })
        }),
        security: wanted.security.map(|_| {
            let failed = SecurityError::ReadFile {
                path: path.to_path_buf(),
                source: copy(),
            };
            (path.to_path_buf(), Err(failed))
        }),
    }
}

/// `functions` are measured for this file when `measured`; else only its facts are read.
fn health_read(
    path: PathBuf,
    measured: bool,
    read: Result<(Vec<FunctionMetrics>, Option<Arc<WidgetFileFacts>>), HealthError>,
) -> HealthRead {
    if measured {
        return HealthRead::Measured { path, read };
    }
    let read = read.and_then(|(_, facts)| {
        facts.ok_or_else(|| HealthError::ParseCancelled { path: path.clone() })
    });
    HealthRead::FactsOnly { path, read }
}
