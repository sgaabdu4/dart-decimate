mod ci_version_gate;
mod cli_action_contract;
mod cli_audit;
mod cli_audit_base_comparison;
mod cli_augment;
mod cli_baseline;
mod cli_boundaries;
mod cli_cache_config;
mod cli_changed_since;
mod cli_ci_template;
mod cli_config;
mod cli_config_path;
mod cli_config_schema;
mod cli_decision_surface;
mod cli_default_command;
mod cli_dependencies;
mod cli_dependency_overrides;
mod cli_dupes;
mod cli_dupes_package_mirrors;
mod cli_duplicate_declarations;
mod cli_error_output;
mod cli_explain;
mod cli_file_scope;
mod cli_fix;
mod cli_flags;
mod cli_flutter_style;
mod cli_flutter_style_usage;
mod cli_health;
mod cli_health_threshold_overrides;
mod cli_hooks;
mod cli_impact;
mod cli_include_entry_exports;
mod cli_init;
mod cli_inspect;
mod cli_interface_signatures;
mod cli_issue_26_false_positives;
mod cli_issue_35_false_positives;
mod cli_issue_37_false_positives;
mod cli_issue_54_false_positives;
mod cli_issue_58_patterns;
mod cli_issue_60_typed_go_router_audit;
mod cli_issue_60_typed_go_router_cycles;
mod cli_issue_filters;
mod cli_large_functions;
mod cli_list;
mod cli_mcp;
mod cli_mcp_runtime;
mod cli_members;
mod cli_package_cycles;
mod cli_part_of;
mod cli_policy;
mod cli_primary_constructors;
mod cli_private_src_import;
mod cli_private_type_leak;
mod cli_private_widget_class;
mod cli_process_exec_arguments;
mod cli_production;
mod cli_public_libraries;
mod cli_release_parity;
mod cli_report_schema;
mod cli_riverpod_codegen;
mod cli_routes;
mod cli_runtime_coverage;
mod cli_runtime_intelligence;
mod cli_schema;
mod cli_security;
mod cli_security_catalogue;
mod cli_security_ci;
mod cli_security_gate;
mod cli_security_issue_18;
mod cli_security_reachability;
mod cli_state_management_reachability;
mod cli_summary;
mod cli_suppressions;
mod cli_typed_route_wrapper_cycles;
mod cli_unrendered_widget;
mod cli_unsupported;
mod cli_unused_more_members;
mod cli_unused_public_members;
mod cli_unused_type;
mod cli_unused_widget_param;
mod cli_unused_widget_param_usage;
mod cli_watch;
mod cli_widget_lifecycle;
mod cli_widget_top_level_function_boundary;
mod cli_workspace;
mod cli_workspaces;
mod common;
mod git_test_isolation;
mod npm_package;
mod review_findings;

#[test]
fn every_test_file_is_listed() -> Result<(), Box<dyn std::error::Error>> {
    let listed = include_str!("main.rs");
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/suite");
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        assert!(
            name == "main" || listed.lines().any(|line| line == format!("mod {name};")),
            "tests/suite/{name}.rs is not listed in main.rs, so its tests do not run"
        );
    }
    Ok(())
}
