"""PostgreSQL DDL schema replay and dynamic SQL (EXECUTE / format / ||) evaluation for RLS checks."""

import re

TableKey = tuple[str, str]
PolicyKey = tuple[TableKey, str]
PolicyHit = tuple[str, int, str]
PolicyState = dict[PolicyKey, tuple[list[PolicyHit], list[PolicyHit]]]
SqlToken = tuple[str, str, int]

PG_FORMAT_SPEC = re.compile(
    r"%(?:%|(?:(?P<pos>[1-9]\d*)\$)?-?(?:(?P<wstar>\*(?:(?P<wpos>[1-9]\d*)\$)?)|\d+)?(?P<conv>[sIL]))"
)
TABLE_CONSTRAINT_STARTS = frozenset(
    {"constraint", "primary", "unique", "foreign", "check", "exclude", "like"}
)


def paren_pairs(tokens: list[SqlToken]) -> dict[int, int]:
    stack: list[int] = []
    pairs: dict[int, int] = {}
    for index, (kind, value, _) in enumerate(tokens):
        if kind == "PUNCT" and value == "(":
            stack.append(index)
        elif kind == "PUNCT" and value == ")" and stack:
            pairs[stack.pop()] = index
    return pairs


def step_depth(tok: SqlToken, depth: int) -> int:
    if tok[:2] == ("PUNCT", "("):
        return depth + 1
    if tok[:2] == ("PUNCT", ")"):
        return max(0, depth - 1)
    return depth


def split_top_level(
    tokens: list[SqlToken],
    delim: tuple[tuple[str, str], ...],
    *,
    drop_empty: bool = False,
) -> list[list[SqlToken]]:
    parts: list[list[SqlToken]] = []
    current: list[SqlToken] = []
    depth, idx, step = 0, 0, len(delim)
    while idx < len(tokens):
        if depth == 0 and tuple(t[:2] for t in tokens[idx : idx + step]) == delim:
            if current or not drop_empty:
                parts.append(current)
            current = []
            idx += step
            continue
        depth = step_depth(tokens[idx], depth)
        current.append(tokens[idx])
        idx += 1
    if current or not drop_empty:
        parts.append(current)
    return parts


def _parse_qualified_table(
    stmt: list[SqlToken], idx: int
) -> tuple[TableKey, int] | None:
    if idx >= len(stmt) or stmt[idx][0] not in {"WORD", "IDENT"}:
        return None
    schema, table = "public", stmt[idx][1]
    idx += 1
    if (
        idx + 1 < len(stmt)
        and stmt[idx][:2] == ("PUNCT", ".")
        and stmt[idx + 1][0] in {"WORD", "IDENT"}
    ):
        schema, table = table, stmt[idx + 1][1]
        idx += 2
    return (schema, table), idx


def _apply_create_table(stmt: list[SqlToken], out: dict[TableKey, set[str]]) -> None:
    idx = 1
    while idx < len(stmt) and stmt[idx][:2] in {
        ("WORD", "temp"),
        ("WORD", "temporary"),
        ("WORD", "unlogged"),
        ("WORD", "global"),
        ("WORD", "local"),
    }:
        idx += 1
    if idx >= len(stmt) or stmt[idx][:2] != ("WORD", "table"):
        return
    idx += 1
    if_not_exists = [t[:2] for t in stmt[idx : idx + 3]] == [
        ("WORD", "if"),
        ("WORD", "not"),
        ("WORD", "exists"),
    ]
    if if_not_exists:
        idx += 3
    parsed = _parse_qualified_table(stmt, idx)
    if parsed is None:
        return
    key, idx = parsed
    if idx >= len(stmt) or stmt[idx][:2] != ("PUNCT", "("):
        return
    close = paren_pairs(stmt).get(idx)
    if close is None:
        return
    if if_not_exists and key in out:
        return
    cols = {
        item[0][1]
        for item in split_top_level(
            stmt[idx + 1 : close], (("PUNCT", ","),), drop_empty=True
        )
        if item[0][0] in {"WORD", "IDENT"}
        and not (item[0][0] == "WORD" and item[0][1] in TABLE_CONSTRAINT_STARTS)
    }
    out[key] = cols


def _rename_policy_table(
    policies: PolicyState | None, old_key: TableKey, new_key: TableKey
) -> None:
    if policies is None or old_key == new_key:
        return
    moved = [(key, policies.pop(key)) for key in list(policies) if key[0] == old_key]
    for (_, pname), val in moved:
        policies[(new_key, pname)] = val


def _drop_policy_table(policies: PolicyState | None, key: TableKey) -> None:
    if policies is None:
        return
    for pkey in [k for k in policies if k[0] == key]:
        policies.pop(pkey, None)


def _apply_alter_action(
    key: TableKey,
    part: list[SqlToken],
    out: dict[TableKey, set[str]],
    policies: PolicyState | None = None,
) -> TableKey:
    action = part[0][1] if part and part[0][0] == "WORD" else ""
    if action == "add":
        pos = 1 + (1 if part[1:2] and part[1][:2] == ("WORD", "column") else 0)
        if [t[:2] for t in part[pos : pos + 3]] == [
            ("WORD", "if"),
            ("WORD", "not"),
            ("WORD", "exists"),
        ]:
            pos += 3
        if (
            pos < len(part)
            and part[pos][0] in {"WORD", "IDENT"}
            and not (part[pos][0] == "WORD" and part[pos][1] in TABLE_CONSTRAINT_STARTS)
        ):
            out.setdefault(key, set()).add(part[pos][1])
    elif action == "drop":
        pos = 1 + (1 if part[1:2] and part[1][:2] == ("WORD", "column") else 0)
        if [t[:2] for t in part[pos : pos + 2]] == [("WORD", "if"), ("WORD", "exists")]:
            pos += 2
        if pos < len(part) and part[pos][0] in {"WORD", "IDENT"} and key in out:
            out[key].discard(part[pos][1])
    elif action == "rename":
        return _apply_alter_rename(key, part, out, policies)
    elif (
        action == "set"
        and len(part) >= 3
        and part[1][:2] == ("WORD", "schema")
        and part[2][0] in {"WORD", "IDENT"}
    ):
        new_key = (part[2][1], key[1])
        if key in out:
            out[new_key] = out.pop(key)
        _rename_policy_table(policies, key, new_key)
        return new_key
    return key


def _apply_alter_rename(
    key: TableKey,
    part: list[SqlToken],
    out: dict[TableKey, set[str]],
    policies: PolicyState | None = None,
) -> TableKey:
    if (
        len(part) >= 3
        and part[1][:2] == ("WORD", "to")
        and part[2][0] in {"WORD", "IDENT"}
    ):
        new_key = (key[0], part[2][1])
        if key in out:
            out[new_key] = out.pop(key)
        _rename_policy_table(policies, key, new_key)
        return new_key
    pos = 1 + (1 if part[1:2] and part[1][:2] == ("WORD", "column") else 0)
    if (
        pos + 2 < len(part)
        and part[pos][0] in {"WORD", "IDENT"}
        and part[pos + 1][:2] == ("WORD", "to")
        and part[pos + 2][0] in {"WORD", "IDENT"}
        and key in out
    ):
        out[key].discard(part[pos][1])
        out[key].add(part[pos + 2][1])
    return key


def _table_stmt_start(stmt: list[SqlToken], min_len: int) -> int | None:
    if len(stmt) < min_len or stmt[1][:2] != ("WORD", "table"):
        return None
    idx = 2
    if [t[:2] for t in stmt[idx : idx + 2]] == [("WORD", "if"), ("WORD", "exists")]:
        idx += 2
    return idx


def _apply_alter_table(
    stmt: list[SqlToken],
    out: dict[TableKey, set[str]],
    policies: PolicyState | None = None,
) -> None:
    idx = _table_stmt_start(stmt, 5)
    if idx is None:
        return
    if idx < len(stmt) and stmt[idx][:2] == ("WORD", "only"):
        idx += 1
    parsed = _parse_qualified_table(stmt, idx)
    if parsed is None:
        return
    key, idx = parsed
    for part in split_top_level(stmt[idx:], (("PUNCT", ","),), drop_empty=True):
        key = _apply_alter_action(key, part, out, policies)


def _apply_drop_table(
    stmt: list[SqlToken],
    out: dict[TableKey, set[str]],
    policies: PolicyState | None = None,
) -> None:
    idx = _table_stmt_start(stmt, 3)
    if idx is None:
        return
    for part in split_top_level(stmt[idx:], (("PUNCT", ","),), drop_empty=True):
        if parsed := _parse_qualified_table(part, 0):
            out.pop(parsed[0], None)
            _drop_policy_table(policies, parsed[0])


def _apply_drop_policy(stmt: list[SqlToken], policies: PolicyState | None) -> None:
    if policies is None or len(stmt) < 5 or stmt[1][:2] != ("WORD", "policy"):
        return
    idx = 2
    if [t[:2] for t in stmt[idx : idx + 2]] == [("WORD", "if"), ("WORD", "exists")]:
        idx += 2
    if idx + 2 >= len(stmt) or stmt[idx][0] not in {"WORD", "IDENT"}:
        return
    pname = stmt[idx][1]
    if stmt[idx + 1][:2] != ("WORD", "on"):
        return
    if parsed := _parse_qualified_table(stmt, idx + 2):
        policies.pop((parsed[0], pname), None)


def apply_ddl_statement(
    stmt: list[SqlToken],
    out: dict[TableKey, set[str]],
    policies: PolicyState | None = None,
) -> None:
    """Update known table columns and active policy state chronologically for CREATE/ALTER/DROP DDL."""
    if not stmt or stmt[0][0] != "WORD":
        return
    head = stmt[0][1]
    if head == "create":
        _apply_create_table(stmt, out)
    elif head == "alter":
        _apply_alter_table(stmt, out, policies)
    elif head == "drop":
        _apply_drop_table(stmt, out, policies)
        _apply_drop_policy(stmt, policies)


def _eval_pg_format(fmt: str, args: list[str | None]) -> str:
    next_idx = 0

    def repl(match: re.Match[str]) -> str:
        nonlocal next_idx
        if match.group(0) == "%%":
            return "%"
        if match.group("wstar"):
            if wpos := match.group("wpos"):
                next_idx = int(wpos)
            else:
                next_idx += 1
        if pos := match.group("pos"):
            arg_idx = int(pos) - 1
            next_idx = arg_idx + 1
        else:
            arg_idx = next_idx
            next_idx += 1
        val = args[arg_idx] if 0 <= arg_idx < len(args) else None
        conv = match.group("conv")
        if conv == "I":
            return '"' + (val or "dyn_ident").replace('"', '""') + '"'
        if conv == "L":
            return "'" + (val or "dyn_lit").replace("'", "''") + "'"
        return val if val is not None else "dyn_expr"

    return PG_FORMAT_SPEC.sub(repl, fmt)


def _format_call_open_paren(tokens: list[SqlToken]) -> int | None:
    if (
        len(tokens) >= 3
        and tokens[0][0] in {"WORD", "IDENT"}
        and tokens[0][1] == "format"
        and tokens[1][:2] == ("PUNCT", "(")
    ):
        return 1
    if (
        len(tokens) >= 5
        and tokens[0][0] in {"WORD", "IDENT"}
        and tokens[0][1] == "pg_catalog"
        and tokens[1][:2] == ("PUNCT", ".")
        and tokens[2][0] in {"WORD", "IDENT"}
        and tokens[2][1] == "format"
        and tokens[3][:2] == ("PUNCT", "(")
    ):
        return 3
    return None


def _eval_sql_atom(tokens: list[SqlToken]) -> str | None:
    if not tokens:
        return None
    if (
        tokens[0][:2] == ("PUNCT", "(")
        and paren_pairs(tokens).get(0) == len(tokens) - 1
    ):
        return _eval_sql_expr(tokens[1:-1])[0]
    if len(tokens) == 1 and tokens[0][0] in {"LIT", "DOLLAR"}:
        return tokens[0][1]
    open_idx = _format_call_open_paren(tokens)
    if open_idx is not None and paren_pairs(tokens).get(open_idx) == len(tokens) - 1:
        arg_lists = split_top_level(
            tokens[open_idx + 1 : -1], (("PUNCT", ","),), drop_empty=True
        )
        evaluated = [_eval_sql_expr(arg)[0] for arg in arg_lists]
        if evaluated and isinstance(evaluated[0], str):
            return _eval_pg_format(evaluated[0], evaluated[1:])
    return None


def _eval_sql_expr(tokens: list[SqlToken]) -> tuple[str | None, int]:
    if not tokens:
        return None, 1
    line = tokens[0][2]
    parts = split_top_level(tokens, (("PUNCT", "|"), ("PUNCT", "|")))
    evaluated = [_eval_sql_atom(part) for part in parts]
    if not any(isinstance(val, str) for val in evaluated):
        return None, line
    return "".join(val if val is not None else "dyn_expr" for val in evaluated), line


def _execute_clause_bodies(tokens: list[SqlToken]) -> list[tuple[str, int]]:
    expr: list[SqlToken] = []
    depth = 0
    for tok in tokens:
        if depth == 0 and tok[0] == "WORD" and tok[1] in {"into", "using"}:
            break
        depth = step_depth(tok, depth)
        expr.append(tok)
    body, line = _eval_sql_expr(expr)
    return [(body, line)] if body else []


def executed_sql_bodies(stmt: list[SqlToken]) -> list[tuple[str, int]]:
    if stmt and stmt[0][:2] == ("WORD", "do"):
        return [
            (body, body_line)
            for kind, body, body_line in stmt[1:]
            if kind in {"DOLLAR", "LIT"} and body
        ]
    bodies: list[tuple[str, int]] = []
    for idx, token in enumerate(stmt):
        if token[:2] == ("WORD", "execute"):
            bodies.extend(_execute_clause_bodies(stmt[idx + 1 :]))
    return bodies
