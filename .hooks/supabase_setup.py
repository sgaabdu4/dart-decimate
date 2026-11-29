"""Conditional Supabase detection, MCP configuration, and SQL RLS auth checking."""

import ast
import ipaddress
import json
import os
import re
import sys
import tomllib
from collections.abc import Iterable
from pathlib import Path, PurePosixPath
from urllib.parse import parse_qsl, unquote, urljoin, urlparse

from gate_config import JsonObject, nonproduction_source
from project_files import read_project_file
from source_scan import SLASH, blank_spans, scanned_spans, unescape_js_string
from supabase_rls import (
    RLS_AUTH_HEADER,
    uncached_rls_auth_hits,
    uncached_rls_auth_lines,
)

__all__ = [
    "RLS_AUTH_HEADER",
    "SUPABASE_CLOUD_MCP_URL",
    "deno_aliases_for",
    "is_supabase_config",
    "reject_unsafe_supabase_mcp",
    "supabase_cloud_host",
    "supabase_cloud_url",
    "supabase_deno_alias_scopes",
    "supabase_server",
    "uncached_rls_auth_hits",
    "uncached_rls_auth_lines",
    "uses_supabase",
]

SUPABASE_CLOUD_MCP_URL = "https://mcp.supabase.com/mcp"
SUPABASE_CONFIG_NAMES = frozenset({"config.toml", "config.jsonc"})
SUPABASE_PROJECT_REF = re.compile(r"^[a-z0-9][a-z0-9-]{1,62}$")
SUPABASE_FEATURES = re.compile(r"^[a-z][a-z0-9_-]*(?:,[a-z][a-z0-9_-]*)*$")
SUPABASE_JS_PKG = (
    r"(?:(?:npm|jsr):|https://(?:esm\.sh|cdn\.jsdelivr\.net/npm|unpkg\.com)/)?"
    r"@supabase/(?:supabase-js|ssr|auth-helpers-[\w-]+)(?:@[^'\"`$/]+)?(?:/[^'\"`$]+)?"
)
SUPABASE_SPEC = re.compile(rf"^{SUPABASE_JS_PKG}$")
SUPABASE_JS_IMPORT = re.compile(
    rf"(?:(?:from|import)\s+['\"]{SUPABASE_JS_PKG}['\"]"
    rf"|\bimport\s*\(\s*(?:['\"]{SUPABASE_JS_PKG}['\"]|`{SUPABASE_JS_PKG}`)\s*(?:,|\))"
    rf"|\brequire\s*\(\s*['\"]@supabase/(?:supabase-js|ssr|auth-helpers-[\w-]+)['\"]\s*\)"
    r"|\b(?:import|export)\s+['\"]package:supabase(?:_flutter)?/)"
)
JS_MODULE_SPEC = re.compile(
    r"""(?:(?:from|import)\s+(?:'((?:\\[\s\S]|[^'\\\n])*)'|"((?:\\[\s\S]|[^"\\\n])*)")"""
    r"""|\bimport\s*\(\s*(?:'((?:\\[\s\S]|[^'\\\n])*)'|"((?:\\[\s\S]|[^"\\\n])*)"|`((?:\\[\s\S]|[^`$\\])*)`)\s*(?:,|\))"""
    r"""|\brequire\s*\(\s*(?:'((?:\\[\s\S]|[^'\\\n])*)'|"((?:\\[\s\S]|[^"\\\n])*)")\s*\))"""
)
SUPABASE_PY_FALLBACK = re.compile(
    r"^\s*(?:from\s+supabase(?:\.\w+)*\s+import\b|import\s+(?:[\w.]+(?:\s+as\s+\w+)?\s*,\s*)*supabase\b)",
    re.MULTILINE,
)
MCP_FILES = (
    (".mcp.json", "mcpServers"),
    (".codex/config.toml", "mcp_servers"),
    (".agents/mcp_config.json", "mcpServers"),
)
CLOUD_MCP_KEYS: dict[str, frozenset[str]] = {
    ".mcp.json": frozenset({"type", "url", "headers"}),
    ".codex/config.toml": frozenset(
        {
            "url",
            "enabled",
            "enabled_tools",
            "disabled_tools",
            "tool_timeout_sec",
            "startup_timeout_sec",
            "bearer_token_env_var",
            "env_http_headers",
            "http_headers",
        }
    ),
    ".agents/mcp_config.json": frozenset(
        {
            "serverUrl",
            "url",
            "disabled",
            "enabledTools",
            "disabledTools",
            "timeoutSeconds",
            "headers",
        }
    ),
}
ENV_REF_VALUE = re.compile(
    r"^(?:Bearer\s+)?(?:\$\{[A-Z_][A-Z0-9_]*\}|\$[A-Z_][A-Z0-9_]*)$"
)
ENV_VAR_NAME = re.compile(r"^[A-Z_][A-Z0-9_]*$")
LOOPBACK_SUPABASE_HOSTS = frozenset({"localhost", "127.0.0.1", "::1"})
LOCAL_SUPABASE_HOSTS = frozenset({"localhost", "127.0.0.1", "::1", "0.0.0.0"})
LOCAL_SUPABASE_SUFFIXES = (".local", ".localhost", ".internal", ".test", ".home.arpa")


def is_supabase_config(relative: Path | PurePosixPath) -> bool:
    """True for supabase/config.toml or supabase/config.jsonc at any depth."""
    return (
        relative.name in SUPABASE_CONFIG_NAMES
        and len(relative.parts) >= 2
        and relative.parts[-2] == "supabase"
    )


def _alias_targets(mapping: object) -> dict[str, str]:
    if not isinstance(mapping, dict):
        return {}
    return {
        key: value
        for key, value in mapping.items()
        if isinstance(key, str) and isinstance(value, str)
    }


def _resolve_local_url(base: Path, spec: str) -> Path | None:
    base_uri = base.resolve().as_uri().rstrip("/") + "/"
    parsed = urlparse(urljoin(base_uri, spec))
    if parsed.scheme != "file":
        return None
    return Path(unquote(parsed.path)).resolve()


def _collect_alias_scopes(
    imports_root: Path,
    scopes_base: Path,
    config: dict[str, object],
    root_resolved: Path,
    out: list[tuple[Path, bool, bool, dict[str, str]]],
) -> None:
    if top := _alias_targets(config.get("imports")):
        out.append((imports_root, False, True, top))
    scopes = config.get("scopes")
    if not isinstance(scopes, dict):
        return
    for prefix, mapping in scopes.items():
        if not isinstance(prefix, str):
            continue
        if not (scoped := _alias_targets(mapping)):
            continue
        target = _resolve_local_url(scopes_base, prefix)
        if target is not None and target.is_relative_to(root_resolved):
            out.append((target, True, prefix.endswith("/"), scoped))


def supabase_deno_alias_scopes(
    root: Path, files: Iterable[Path]
) -> list[tuple[Path, bool, bool, dict[str, str]]]:
    """Collect scoped Deno import-map alias targets (including external importMap files and exact vs prefix scopes)."""
    from untrusted_input import jsonc_config

    root_resolved = root.resolve()
    found: list[tuple[Path, bool, bool, dict[str, str]]] = []
    for path in files:
        if path.name not in {"deno.json", "deno.jsonc"}:
            continue
        relative = path.relative_to(root)
        if nonproduction_source(relative) or {".agents", ".claude", ".hooks"} & set(
            relative.parts
        ):
            continue
        try:
            config = jsonc_config(path.name, path.read_text(errors="replace"))
        except (OSError, ValueError, TypeError):
            continue
        base = path.parent.resolve()
        _collect_alias_scopes(base, base, config, root_resolved, found)
        imp_map = (
            config.get("importMap")
            if not isinstance(config.get("imports"), dict)
            and not isinstance(config.get("scopes"), dict)
            else None
        )
        if (
            isinstance(imp_map, str)
            and (map_path := _resolve_local_url(path.parent, imp_map))
            and map_path.is_relative_to(root_resolved)
            and map_path.is_file()
        ):
            try:
                map_cfg = jsonc_config(
                    map_path.name, map_path.read_text(errors="replace")
                )
            except (OSError, ValueError, TypeError):
                continue
            _collect_alias_scopes(
                base, map_path.parent.resolve(), map_cfg, root_resolved, found
            )
    return found


def deno_aliases_for(
    path: Path, scopes: list[tuple[Path, bool, bool, dict[str, str]]]
) -> list[dict[str, str]]:
    """Return matching Deno import-map scopes ordered from most specific to least specific."""
    if not scopes:
        return []
    resolved = path.resolve()
    matching = [
        item
        for item in scopes
        if resolved == item[0] or (item[2] and resolved.is_relative_to(item[0]))
    ]
    matching.sort(
        key=lambda item: (len(item[0].parts), item[1], not item[2]), reverse=True
    )
    return [mapping for _, _, _, mapping in matching]


def _resolve_in_mapping(spec: str, mapping: dict[str, str]) -> str | None:
    if spec in mapping:
        return mapping[spec]
    candidates: list[tuple[int, bool, str]] = []
    for key, target in mapping.items():
        if key.endswith("/") and spec.startswith(key):
            candidates.append((len(key), True, target))
        elif (
            not key.endswith("/")
            and spec.startswith(f"{key}/")
            and target.startswith(("npm:", "jsr:"))
        ):
            candidates.append((len(key) + 1, False, target))
    if not candidates:
        return None
    return max(candidates, key=lambda item: (item[0], item[1]))[2]


def _spec_resolves_to_supabase(spec: str, maps: list[dict[str, str]]) -> bool:
    for mapping in maps:
        if (target := _resolve_in_mapping(spec, mapping)) is not None:
            return SUPABASE_SPEC.match(target) is not None
    return False


def _normalize_alias_maps(
    aliases: list[dict[str, str]] | dict[str, bool] | frozenset[str],
) -> list[dict[str, str]]:
    if isinstance(aliases, list):
        return aliases
    if isinstance(aliases, dict):
        return [
            {
                key: "@supabase/supabase-js" if is_sb else "./local.ts"
                for key, is_sb in aliases.items()
            }
        ]
    return [{key: "@supabase/supabase-js" for key in aliases}] if aliases else []


def _python_imports_supabase(source: str) -> bool:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return SUPABASE_PY_FALLBACK.search(source) is not None
    for node in ast.walk(tree):
        if isinstance(node, ast.Import) and any(
            alias.name == "supabase" or alias.name.startswith("supabase.")
            for alias in node.names
        ):
            return True
        if (
            isinstance(node, ast.ImportFrom)
            and node.level == 0
            and node.module is not None
            and (node.module == "supabase" or node.module.startswith("supabase."))
        ):
            return True
    return False


def _slash_imports_supabase(
    source: str,
    suffix: str,
    aliases: list[dict[str, str]] | dict[str, bool] | frozenset[str] = frozenset(),
) -> bool:
    raw_spans = scanned_spans(source, suffix)
    cleaned = blank_spans(
        source,
        ((start, end) for is_comment, start, end, _ in raw_spans if is_comment),
    )
    spans = [(start, end) for _, start, end, _ in raw_spans]
    for match in SUPABASE_JS_IMPORT.finditer(cleaned):
        pos = match.start()
        if not any(start <= pos < end for start, end in spans):
            return True
    maps = _normalize_alias_maps(aliases)
    has_sb_alias = any(
        SUPABASE_SPEC.match(target) for mapping in maps for target in mapping.values()
    )
    if not has_sb_alias and "\\" not in source:
        return False
    for match in JS_MODULE_SPEC.finditer(cleaned):
        pos = match.start()
        if any(start <= pos < end for start, end in spans):
            continue
        raw = next((group for group in match.groups() if group is not None), "")
        spec = unescape_js_string(raw)
        if SUPABASE_SPEC.match(spec) or (
            has_sb_alias and _spec_resolves_to_supabase(spec, maps)
        ):
            return True
    return False


def uses_supabase(
    source: str,
    suffix: str = "",
    aliases: list[dict[str, str]] | dict[str, bool] | frozenset[str] = frozenset(),
) -> bool:
    maps = _normalize_alias_maps(aliases)
    sb_keys = [
        key.rstrip("/")
        for mapping in maps
        for key, target in mapping.items()
        if SUPABASE_SPEC.match(target)
    ]
    if (
        "supabase" not in source
        and "\\" not in source
        and not any(alias in source for alias in sb_keys)
    ):
        return False
    if suffix == ".py":
        return _python_imports_supabase(source)
    if suffix in SLASH:
        return _slash_imports_supabase(source, suffix, maps)
    return SUPABASE_JS_IMPORT.search(source) is not None or _python_imports_supabase(
        source
    )


def _valid_cloud_param(key: str, value: str) -> bool:
    if key == "project_ref":
        return SUPABASE_PROJECT_REF.fullmatch(value) is not None
    if key == "read_only":
        return value in {"true", "false"}
    if key == "features":
        return SUPABASE_FEATURES.fullmatch(value) is not None
    return False


def supabase_cloud_url(value: object) -> bool:
    if not isinstance(value, str) or "#" in value:
        return False
    parsed = urlparse(value)
    if (
        parsed.scheme != "https"
        or parsed.netloc != "mcp.supabase.com"
        or parsed.path not in {"/mcp", "/mcp/"}
        or parsed.username
        or parsed.password
        or parsed.port is not None
        or parsed.fragment
    ):
        return False
    if not parsed.query:
        return True
    pairs = parse_qsl(parsed.query, keep_blank_values=True)
    seen: set[str] = set()
    for key, param_value in pairs:
        if key in seen or not _valid_cloud_param(key, param_value):
            return False
        seen.add(key)
    return True


def _canonical_cloud_url(url: str) -> tuple[str, tuple[tuple[str, str], ...]]:
    parsed = urlparse(url)
    params = tuple(sorted(parse_qsl(parsed.query, keep_blank_values=True)))
    return parsed.path.rstrip("/"), params


def supabase_cloud_host(url_value: str) -> bool:
    endpoint = urlparse(url_value)
    if endpoint.scheme not in {"http", "https"} or not endpoint.hostname:
        raise ValueError("SUPABASE_URL must be the deployed HTTP(S) endpoint")
    host = endpoint.hostname
    return host == "supabase.co" or host.endswith(".supabase.co")


def _supabase_url_project_ref(url_value: str) -> str | None:
    host = urlparse(url_value).hostname or ""
    if not host.endswith(".supabase.co"):
        return None
    prefix = host.removesuffix(".supabase.co")
    if "." in prefix or SUPABASE_PROJECT_REF.fullmatch(prefix) is None:
        return None
    return prefix


def _is_loopback_supabase_url(url_value: str) -> bool:
    host = (urlparse(url_value).hostname or "").lower().rstrip(".")
    if host in LOOPBACK_SUPABASE_HOSTS:
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def _is_local_or_internal_supabase_url(url_value: str) -> bool:
    endpoint = urlparse(url_value)
    host = (endpoint.hostname or "").lower().rstrip(".")
    try:
        ipaddress.ip_address(host)
        return True
    except ValueError:
        pass
    return (
        endpoint.scheme == "http"
        or host in LOCAL_SUPABASE_HOSTS
        or host.endswith(LOCAL_SUPABASE_SUFFIXES)
    )


def _is_local_supabase_mcp_url(value: object) -> bool:
    if not isinstance(value, str) or "#" in value:
        return False
    parsed = urlparse(value)
    if (
        parsed.scheme != "http"
        or not _is_loopback_supabase_url(value)
        or parsed.path.rstrip("/") != "/mcp"
        or parsed.username
        or parsed.password
        or parsed.fragment
    ):
        return False
    if not parsed.query:
        return True
    pairs = parse_qsl(parsed.query, keep_blank_values=True)
    return all(_valid_cloud_param(key, val) for key, val in pairs)


def _is_cloud_mcp_hostname(val: object) -> bool:
    return (
        isinstance(val, str)
        and (urlparse(val).hostname or "").lower() == "mcp.supabase.com"
    )


def _secret_free_headers(host_file: str, server: JsonObject) -> None:
    if "bearer_token_env_var" in server:
        var = server["bearer_token_env_var"]
        if not isinstance(var, str) or ENV_VAR_NAME.fullmatch(var) is None:
            raise ValueError(
                f"Unsupported existing Supabase MCP entry in {host_file}; bearer_token_env_var must be an environment variable name"
            )
    if "env_http_headers" in server:
        env_hdrs = server["env_http_headers"]
        if not isinstance(env_hdrs, dict) or not all(
            isinstance(k, str)
            and isinstance(v, str)
            and ENV_VAR_NAME.fullmatch(v) is not None
            for k, v in env_hdrs.items()
        ):
            raise ValueError(
                f"Unsupported existing Supabase MCP entry in {host_file}; env_http_headers values must be environment variable names"
            )
    for key in ("headers", "http_headers"):
        if key not in server:
            continue
        hdrs = server[key]
        if not isinstance(hdrs, dict) or not all(
            isinstance(k, str)
            and isinstance(v, str)
            and ENV_REF_VALUE.fullmatch(v.strip()) is not None
            for k, v in hdrs.items()
        ):
            raise ValueError(
                f"Unsupported existing Supabase MCP entry in {host_file}; {key} may only reference environment variables (no hardcoded tokens)"
            )


def _legacy_stdio(server: JsonObject) -> bool:
    command = server.get("command")
    args = server.get("args")
    if isinstance(command, str) and "@supabase/mcp-server-supabase" in command:
        return True
    return isinstance(args, list) and any(
        isinstance(arg, str) and "@supabase/mcp-server-supabase" in arg for arg in args
    )


def _legacy_stdio_has_literal_secret(server: JsonObject) -> bool:
    args = server.get("args")
    if not isinstance(args, list):
        return False
    for idx, arg in enumerate(args):
        if not isinstance(arg, str):
            continue
        if arg.startswith("--access-token="):
            val = arg.split("=", 1)[1].strip()
            if val and ENV_REF_VALUE.fullmatch(val) is None:
                return True
        elif arg == "--access-token" and idx + 1 < len(args):
            nxt = str(args[idx + 1]).strip()
            if nxt and ENV_REF_VALUE.fullmatch(nxt) is None:
                return True
    return False


def reject_unsafe_supabase_mcp(
    servers: object, source: str, *, require_migration: bool = True
) -> None:
    """Refuse legacy stdio Supabase MCP entries (or hardcoded secrets) and unsafe mcp.supabase.com URLs."""
    if not isinstance(servers, dict):
        return
    for name, entry in servers.items():
        if not isinstance(entry, dict):
            continue
        if _legacy_stdio(entry) and (
            require_migration or _legacy_stdio_has_literal_secret(entry)
        ):
            raise ValueError(
                f"Legacy Supabase stdio entry {name!r} in {source} is not supported; "
                "remove @supabase/mcp-server-supabase and migrate to Cloud OAuth or ./scripts/supabase-mcp"
            )
        for key in ("url", "serverUrl"):
            if _is_cloud_mcp_hostname(entry.get(key)):
                _validate_url_entry(source, entry)
                break


def _url_project_ref(url: str) -> str | None:
    query = urlparse(url).query
    for key, value in parse_qsl(query, keep_blank_values=True):
        if key == "project_ref" and value:
            return value
    return None


def _raw_supabase_entries(root: Path) -> list[tuple[str, JsonObject]]:
    found: list[tuple[str, JsonObject]] = []
    for name, section in MCP_FILES:
        path = root / name
        if not path.is_file():
            continue
        parsed = read_project_file(
            path, root, tomllib.loads if name.endswith(".toml") else json.loads
        )
        servers = parsed.get(section, {})
        reject_unsafe_supabase_mcp(servers, name)
        if not isinstance(servers, dict) or "supabase" not in servers:
            continue
        entry = servers["supabase"]
        if not isinstance(entry, dict):
            raise TypeError(
                f"Unsupported existing Supabase MCP entry in {name}; expected an object"
            )
        found.append((name, entry))
    return found


def _validate_url_entry(host_file: str, server: JsonObject) -> None:
    url = server.get("url")
    server_url = server.get("serverUrl")
    if host_file in {".mcp.json", ".codex/config.toml"} and "serverUrl" in server:
        raise ValueError(
            f"Unsupported existing Supabase MCP entry in {host_file}; use 'url' instead of 'serverUrl'"
        )
    allowed_keys = CLOUD_MCP_KEYS.get(host_file, frozenset({"type", "url"}))
    if unexpected := sorted(set(server) - allowed_keys):
        raise ValueError(
            f"Unsupported existing Supabase MCP entry in {host_file}; remove unsupported fields ({', '.join(unexpected)}) so no credentials are stored in tracked MCP config"
        )
    _secret_free_headers(host_file, server)
    if url is not None and server_url is not None and url != server_url:
        raise ValueError(
            f"Unsupported existing Supabase MCP entry in {host_file}; resolve or migrate it before setup"
        )
    chosen = url if url is not None else server_url
    transport = server.get("type")
    if transport not in (None, "http") or not (
        supabase_cloud_url(chosen) or _is_local_supabase_mcp_url(chosen)
    ):
        raise ValueError(
            f"Unsupported existing Supabase MCP entry in {host_file}; resolve or migrate it before setup"
        )


def _validate_existing_entries(
    root: Path, entries: list[tuple[str, JsonObject]]
) -> None:
    from mcp_setup import repository_launcher

    for host_file, server in entries:
        if _legacy_stdio(server):
            raise ValueError(
                "Legacy Supabase stdio entry needs Cloud OAuth or the repository secret-loading "
                "launcher ./scripts/supabase-mcp; preserve settings and migrate before setup"
            )
        if server.get("url") is not None or server.get("serverUrl") is not None:
            _validate_url_entry(host_file, server)
            continue
        transport = server.get("type")
        if (
            (host_file.endswith(".toml") and "type" in server)
            or transport not in (None, "stdio")
            or repository_launcher(root, server.get("command")) is None
        ):
            raise ValueError(
                f"Unsupported existing Supabase MCP entry in {host_file}; resolve or migrate it before setup"
            )


def _apply_project_ref(
    by_key: dict[tuple[str, tuple[tuple[str, str], ...]], str],
    project_ref: str,
    host_ref: str | None,
) -> None:
    if SUPABASE_PROJECT_REF.fullmatch(project_ref) is None:
        raise ValueError(
            "SUPABASE_PROJECT_REF must contain only lowercase letters, digits and hyphens"
        )
    if host_ref is not None and host_ref != project_ref:
        raise ValueError(
            "Conflicting SUPABASE_URL and SUPABASE_PROJECT_REF; resolve the intended project before setup"
        )
    if not by_key:
        default = f"{SUPABASE_CLOUD_MCP_URL}?project_ref={project_ref}&read_only=true"
        by_key[_canonical_cloud_url(default)] = default
    elif any(_url_project_ref(url) != project_ref for url in by_key.values()):
        raise ValueError(
            "Conflicting SUPABASE_PROJECT_REF and Supabase MCP URL; resolve the intended project before setup"
        )


def _resolve_cloud_url(
    existing: list[JsonObject], host_ref: str | None = None
) -> str | None:
    from mcp_setup import server_url

    by_key: dict[tuple[str, tuple[tuple[str, str], ...]], str] = {}
    for server in existing:
        if supabase_cloud_url(url := server_url(server)):
            by_key.setdefault(_canonical_cloud_url(str(url)), str(url))
    env_url = os.environ.get("SUPABASE_MCP_URL", "").strip() or None
    if env_url is not None:
        if not supabase_cloud_url(env_url):
            raise ValueError(
                "SUPABASE_MCP_URL must use https://mcp.supabase.com/mcp with only documented query parameters and no fragments"
            )
        by_key.setdefault(_canonical_cloud_url(env_url), env_url)
    if project_ref := os.environ.get("SUPABASE_PROJECT_REF", "").strip():
        _apply_project_ref(by_key, project_ref, host_ref)
    if len(by_key) > 1:
        raise ValueError(
            "Conflicting Supabase MCP targets; resolve the intended service before setup"
        )
    chosen = next(iter(by_key.values()), None)
    if (
        chosen is not None
        and host_ref is not None
        and _url_project_ref(chosen) != host_ref
    ):
        raise ValueError(
            "Conflicting SUPABASE_URL project and Supabase MCP URL; resolve the intended project before setup"
        )
    return chosen


def _existing_launcher(root: Path, existing: list[JsonObject]) -> str | None:
    from mcp_setup import repository_launcher

    launchers = {
        launcher
        for server in existing
        if (launcher := repository_launcher(root, server.get("command"))) is not None
    }
    if len(launchers) > 1:
        raise ValueError(
            "Conflicting Supabase launcher definitions; resolve the intended service before setup"
        )
    return next(iter(launchers), None)


def _pending_supabase(self_hosted: bool) -> None:
    if self_hosted:
        print(
            "MCP setup pending: self-hosted Supabase requires executable scripts/supabase-mcp loading "
            "the existing gitignored env file; follow .agents/skills/supabase-backend/references/deploy-and-mcp.md "
            "before setup. Never put keys or tokens in tracked MCP configuration.",
            file=sys.stderr,
        )
        return
    print(
        "MCP setup pending: Supabase needs the project target. Reuse existing project configuration; "
        "ask only if unresolved, then supply SUPABASE_PROJECT_REF or SUPABASE_MCP_URL for Cloud OAuth, "
        "or executable scripts/supabase-mcp for self-hosted. Follow "
        ".agents/skills/supabase-backend/references/deploy-and-mcp.md.",
        file=sys.stderr,
    )


def supabase_server(root: Path) -> JsonObject | None:
    """Resolve Cloud OAuth or self-hosted Supabase MCP without storing secrets in tracked config."""
    from mcp_setup import repository_launcher, service_value

    entries = _raw_supabase_entries(root)
    _validate_existing_entries(root, entries)
    existing = [entry for _, entry in entries]
    configured_launcher = _existing_launcher(root, existing)
    url_value = service_value(existing, "SUPABASE_URL")
    host_cloud = supabase_cloud_host(url_value) if url_value is not None else None
    local_host = (
        _is_local_or_internal_supabase_url(url_value)
        if url_value is not None
        else False
    )
    loopback_host = (
        _is_loopback_supabase_url(url_value) if url_value is not None else False
    )
    host_ref = (
        _supabase_url_project_ref(url_value)
        if url_value is not None and host_cloud
        else None
    )
    from mcp_setup import server_url as _mcp_server_url

    local_mcp_urls = {
        str(url)
        for server in existing
        if _is_local_supabase_mcp_url(url := _mcp_server_url(server))
    }
    repo_script = repository_launcher(root, "./scripts/supabase-mcp")
    cloud_url = _resolve_cloud_url(existing, host_ref)
    if cloud_url is not None:
        if local_host and not loopback_host:
            raise ValueError(
                "Existing Supabase Cloud MCP conflicts with self-hosting; resolve the migration before setup"
            )
        if configured_launcher is not None or repo_script is not None or local_mcp_urls:
            raise ValueError(
                "Existing Supabase local MCP conflicts with Cloud OAuth; preserve it and resolve the migration before setup"
            )
        return {"url": cloud_url}
    if len(local_mcp_urls) > 1:
        raise ValueError(
            "Conflicting Supabase MCP targets; resolve the intended service before setup"
        )
    if local_mcp_urls:
        return {"url": next(iter(local_mcp_urls))}
    if configured_launcher is not None:
        if host_cloud is True:
            raise ValueError(
                "Existing Supabase local MCP conflicts with Cloud OAuth; preserve it and resolve the migration before setup"
            )
        if any(
            server.get("command") == configured_launcher
            and (server.get("args") or server.get("env"))
            for server in existing
        ):
            raise ValueError(
                "Reuse the Supabase launcher with its existing secret owner; migrate arguments/env before sharing it across hosts"
            )
        return {"command": configured_launcher}
    if host_cloud is not True and repo_script is not None:
        return {"command": repo_script}
    _pending_supabase(local_host)
    return None
