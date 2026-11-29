"""The visible-change test and the shipping checks for screen evidence: measured captures, the look record and the plan's reference."""

import fnmatch
import hashlib
import json
import re
import subprocess
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Protocol, cast
from urllib.parse import urlparse

from gate_config import JsonValue
from plans import _is_test as is_test_path
from ui_rules import COMMENT_LINE, is_theme_path

HTTP_STATUS_LINE = re.compile(r"(?im)^HTTP/\S+\s+(\d{3})\b")
CONTENT_TYPE_HEADER = re.compile(r"(?im)^content-type:\s*([^\r\n]+)")
CONTENT_LENGTH_HEADER = re.compile(r"(?im)^content-length:\s*([^\r\n]+)")
MARKUP = frozenset(
    (".tsx", ".jsx", ".vue", ".svelte", ".astro", ".html", ".css", ".scss", ".less")
)
ASSETS = frozenset(
    (".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".ico", ".svg")
    + (".woff", ".woff2", ".ttf", ".otf")
)
CATALOG_FOLDERS = frozenset(("l10n", "locales", "i18n", "messages"))
PAGE_WRITE = re.compile(
    r"innerHTML|textContent|createElement|\.style\b|className|classList"
)
SURFACE_ROUTES = re.compile(
    r"(?m)^Surface: *\w+ — (/[^\s,]*(?:(?:,\s*(?:and\s+)?|\s+and\s+)/[^\s,]*)*)"
)
ROUTE_TOKEN = re.compile(r"/[^\s,]*")
ROUTE_PARAM = re.compile(r"(\[[^\]/]+\])")
PLAN_PATH_TOKEN = re.compile(
    r"[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.*-]+)+/?|[A-Za-z0-9_.-]+/"
)
TEMPLATE_MARKUP = re.compile(r"""(?:^|[\s`'">])</?[a-z][\w-]*(?:\s[^<>]*)?/?>""")
STRING_LITERAL = re.compile(r"""(["'])(?:(?!\1)[^\\\n]|\\.)+\1""")
SWIFT_VIEW = re.compile(
    r"\b(?:struct|class|extension)\s+\w+\s*:[^{]*\b(?:View|UIView|NSView|UIViewController|NSViewController)\b"
)
UX_SECTION = re.compile(r"(?ms)^## ux_reference\n(.*?)(?=^## |\Z)")
NOT_APPLICABLE = re.compile(r"N/A — \S")
UNCHANGED_LINE = re.compile(
    r"N/A — unchanged: !\[[^\]]*\]\(([^)\s]+)\) !\[[^\]]*\]\(([^)\s]+)\) — \S"
)
CAPTURE_NAME = re.compile(r"(.+)-(\d+)\.png")
NATIVE = (".dart", ".swift", ".arb")
MERGE_ROUTE = (
    "A PR that was merged outside ship has more routes: in a clean checkout of the base branch at its merge commit ({commit}), "
    "or at a later commit that changed only test files, plans and Hard Eng files, take the After images again "
    "(`browser capture` for a web screen, native screenshots for a native one), then run "
    "`look <After images>`; put those After images and the `Look review:` block in the PR body, replace any Before image of the body that is gone with a capture of the base branch from before the merge, then run delivered again. "
    "When the screen has findings in parts that the PR did not change, fix the screen on the base branch through a normal PR; "
    "then in a clean checkout of the base branch at or after that fix, run `browser capture` and `look <After images>`, "
    "put the After images and the `Look review:` block in the merged PR's body, and run delivered again. "
    "Delivered then judges the whole screen at that later commit, and a finding there still refuses."
)


@dataclass(frozen=True)
class Change:
    path: str
    patch: str | None
    text: str | None = None


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def changed_lines(patch: str) -> list[str]:
    return [
        line[1:]
        for line in patch.splitlines()
        if line[:1] in "+-" and not line.startswith(("+++", "---"))
    ]


def is_visible(change: Change) -> bool:
    """Whether the change alters what a user sees: a test file never does; a file with no patch always may."""
    path = PurePosixPath(change.path)
    if is_test_path(path):
        return False
    if change.patch is None:
        return True
    lines = changed_lines(change.patch)
    if not any(line.strip() and not COMMENT_LINE.match(line) for line in lines):
        return False
    suffix = path.suffix.lower()
    if suffix in MARKUP or suffix in ASSETS or is_theme_path(change.path):
        return True
    if suffix == ".arb" or (
        suffix == ".json" and CATALOG_FOLDERS & {part.lower() for part in path.parts}
    ):
        return True
    text = change.text if change.text is not None else "\n".join(lines)
    if change.text is None and suffix in {".dart", ".swift"}:
        return suffix == ".swift" or "lib" in path.parts
    if suffix == ".dart":
        removed = any(
            line.startswith("-") and not line.startswith("---")
            for line in change.patch.splitlines()
        )
        return "lib" in path.parts and (
            removed
            or "Widget" in text
            or any(STRING_LITERAL.search(line) for line in lines)
        )
    if suffix == ".swift":
        return bool(SWIFT_VIEW.search(text))
    return suffix in {".js", ".ts"} and any(
        PAGE_WRITE.search(line) or TEMPLATE_MARKUP.search(line) for line in lines
    )


def matches(name: str, patterns: list[str]) -> bool:
    """Whether the path is a UI file: under `ui_paths` and not a file that a Hard Eng update installs."""
    if not any(fnmatch.fnmatchcase(name, pattern) for pattern in patterns):
        return False
    from update import maybe_installed

    return not maybe_installed(name)


def ui_names(item: Mapping[str, object], patterns: list[str]) -> list[tuple[str, bool]]:
    """The names of a changed file under `ui_paths`: its new name, or the old name of a file moved out (a removal, so no patch)."""
    name = str(item["filename"])
    if matches(name, patterns):
        return [(name, True)]
    previous = item.get("previous_filename")
    if previous is not None and matches(str(previous), patterns):
        return [(str(previous), False)]
    return []


def visible_files(changes: list[Change]) -> list[str]:
    return [change.path for change in changes if is_visible(change)]


def reference_section(plan_text: str) -> str:
    found = UX_SECTION.search(plan_text)
    return found[1].strip() if found else ""


def reference_problem(
    plan_text: str, visible: list[str], body: str, unchanged_note: bool
) -> str | None:
    """A not-applicable ux_reference, or the PR note `UI appearance: unchanged`, on a visible change."""
    if not visible:
        return None
    reference = reference_section(plan_text)
    named = ", ".join(visible[:3]) + (
        f" and {len(visible) - 3} more" if len(visible) > 3 else ""
    )
    if NOT_APPLICABLE.match(reference) and not UNCHANGED_LINE.match(reference):
        return (
            f"the branch changes what users see ({named}), but ux_reference says N/A; "
            "write the real reference, or `N/A — unchanged: ![Before](<file>) ![After](<file>) — <screen and state>` "
            "with equal captures of the base and the head"
        )
    if unchanged_note and not UNCHANGED_LINE.match(reference):
        return (
            f"`UI appearance: unchanged` on a visible change ({named}) stands only beside the plan line "
            "`N/A — unchanged: ![Before](<file>) ![After](<file>) — <screen and state>`"
        )
    return None


def plan_owns_visible(text: str, visible: list[str]) -> list[str]:
    """The visible files that the plan names, by path, by folder or by glob."""
    tokens = set(PLAN_PATH_TOKEN.findall(text))
    owned: list[str] = []
    for name in visible:
        if name in text or any(
            (token.endswith("/") and name.startswith(token))
            or fnmatch.fnmatchcase(name, token)
            for token in tokens
        ):
            owned.append(name)
    return owned


def plans_reference_problem(
    plans: list[str], visible: list[str], body: str = "", unchanged_note: bool = False
) -> str | None:
    """The reference problem of the changed plans on a visible change: with several plans, each plan that names a visible file is judged on those files, and otherwise one plan that fits all of them is enough."""
    if not plans:
        return None
    for text in plans:
        owned = plan_owns_visible(text, visible)
        if (len(plans) == 1 or owned) and (
            problem := reference_problem(text, owned or visible, body, unchanged_note)
        ):
            return problem
    problems = [
        reference_problem(text, visible, body, unchanged_note) for text in plans
    ]
    return None if None in problems else problems[0]


def browser_record_files(root: Path) -> list[tuple[Path, dict[str, object]]]:
    folder = root / ".hard-eng/browser"
    found: list[tuple[Path, dict[str, object]]] = []
    for path in sorted(folder.glob("*.json")) if folder.is_dir() else []:
        try:
            record = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if isinstance(record, dict) and "sha256" in record and "image" in record:
            found.append((path, record))
    return found


GUIDELINES = (
    "textContrastGuideline",
    "labeledTapTargetGuideline",
    "iOSTapTargetGuideline",
    "androidTapTargetGuideline",
)


def guideline_problem(root: Path, visible: list[str]) -> str | None:
    """Each changed Flutter screen file has a widget test that imports it and checks the four accessibility guidelines."""
    from flutter_screens import flutter_packages, screen_files

    screens = [name for name in screen_files(root, visible) if name.endswith(".dart")]
    packages = flutter_packages(root)
    for screen in screens:
        base = next(item for item in packages if screen.startswith(f"{item}lib/"))
        inside = screen.removeprefix(f"{base}lib/")
        tests = [
            path.read_text(errors="replace")
            for path in sorted((root / base / "test").rglob("*_test.dart"))
        ]
        covering = [
            text for text in tests if inside in text and "meetsGuideline" in text
        ]
        if not covering:
            return f"the Flutter screen {screen} changed, but no widget test imports it and calls meetsGuideline; add one"
        for guideline in GUIDELINES:
            if not any(guideline in text for text in covering):
                return f"the widget test for {screen} does not check {guideline}; add it with meetsGuideline"
    return None


def merge_base(
    root: Path, base_ref: str, head: str = "HEAD", base_sha: str | None = None
) -> str:
    target = head or "HEAD"
    remote_ref = f"origin/{base_ref}"
    for ref in (base_sha, remote_ref) if base_sha else (remote_ref,):
        done = subprocess.run(
            ["git", "merge-base", target, ref],
            cwd=root,
            capture_output=True,
            text=True,
            check=False,
        )
        if done.returncode == 0:
            return done.stdout.strip()
    return ""


def _finding_rules(record: Mapping[str, object]) -> str:
    return ", ".join(
        sorted(
            {
                str(item.get("rule"))
                for item in cast(list[dict[str, object]], record["findings"])
            }
        )
    )


def _capture_stems(
    root: Path,
    records: list[dict[str, object]],
    digest: str,
    head: str,
    *,
    allow_dirty: bool = False,
) -> list[str]:
    """The capture sets of the image with this digest that count at the head (see capture_fresh.capture_current), or every set when none does."""
    from capture_fresh import capture_current

    stems = list(
        dict.fromkeys(_stem(item) for item in records if item["sha256"] == digest)
    )
    current = [
        stem
        for stem in stems
        if any(
            capture_current(root, item, head, allow_dirty=allow_dirty)
            for item in records
            if _stem(item) == stem
        )
    ]
    return current or stems


def measure_found(
    root: Path, head: str, digests: list[str]
) -> list[tuple[Path, dict[str, object]]]:
    """The browser records of the head for the images with these digests."""
    items = browser_record_files(root)
    records = [record for _, record in items]
    sets = {digest: _capture_stems(root, records, digest, head) for digest in digests}
    return [
        (path, record)
        for path, record in items
        if _stem(record) in sets.get(str(record["sha256"]), [])
    ]


def measure_verdict(root: Path, head: str, digests: list[str]) -> tuple[str, str]:
    """The verdict of the browser records of the head on the images with these digests: Fail with the findings, Pass with the widths measured, N/A when no image has a record."""
    found = measure_found(root, head, digests)
    if not found:
        return "N/A", "no measure record for these images; `browser capture` writes one"
    if failed := [record for _, record in found if record.get("findings")]:
        return "Fail", "; ".join(
            f"{record['image']} has findings ({_finding_rules(record)})"
            for record in failed
        ) + "; fix the screen and capture it again"
    widths = sorted({int(str(record["width"])) for _, record in found})
    seen = ", ".join(map(str, widths[:-1]))
    where = f"{seen} and {widths[-1]}" if seen else str(widths[-1])
    texts = b"".join(path.read_bytes() for path in sorted(path for path, _ in found))
    return "Pass", f"0 findings at {where} (record {sha256(texts)[:12]})"


def _unchanged_width_problem(
    root: Path,
    by_image: Mapping[str, tuple[Path, dict[str, object]]],
    stems: list[str],
    width: int,
    head: str,
    base: str,
    *,
    routes: Sequence[str],
    allow_dirty_after: bool,
    min_mtime_ns: int,
) -> str | None:
    from capture_fresh import capture_current

    before_entry = by_image.get(f"{stems[0]}-{width}.png")
    after_entry = by_image.get(f"{stems[1]}-{width}.png")
    if before_entry is None or after_entry is None:
        return f"the unchanged pair has no measured record at {width} px; capture it at every width"
    _, before = before_entry
    after_path, after = after_entry
    for side, record in (("Before", before), ("After", after)):
        if off_surface(str(record.get("route", "")), routes):
            return (
                f"the unchanged {side} capture {record['image']} is of the page "
                f"{record.get('route') or 'unknown'}, but the plan names {', '.join(routes)}; capture the changed screen"
            )
    if before["sha256"] != after["sha256"]:
        return f"the unchanged pair differs at {width} px; the screen changed, so write a real ux_reference"
    if not (
        capture_current(root, before, base, allow_dirty=True)
        and capture_current(root, after, head, allow_dirty=True)
    ):
        return (
            f"the unchanged pair must be a Before taken at the base ({base[:12]}) and an After taken at the head ({head[:12]}) at {width} px, "
            "or taken at an earlier clean commit from which only test files, plans and Hard Eng files changed since"
        )
    if before.get("dirty") or (not allow_dirty_after and after.get("dirty")):
        return f"the unchanged pair was taken with uncommitted changes at {width} px; commit and capture again"
    if min_mtime_ns and after_path.stat().st_mtime_ns < min_mtime_ns:
        return f"the unchanged pair predates the latest UI edit at {width} px; capture again"
    for side, record in (("Before", before), ("After", after)):
        if record.get("findings"):
            return f"the unchanged {side} capture {record['image']} has findings ({_finding_rules(record)}); fix the screen and capture again"
    return None


def unchanged_problem(
    root: Path,
    reference: str,
    head: str,
    base: str,
    *,
    routes: Sequence[str] = (),
    allow_dirty_after: bool = False,
    min_mtime_ns: int = 0,
    evidence: Path | None = None,
) -> str | None:
    """The plan's `N/A — unchanged:` pair: equal captures at every width, the Before at the base and the After at the head (or at an earlier commit that counts, see capture_fresh.capture_current), each from a clean checkout. `root` is the checkout that holds the head; the records are in `evidence` when it is another folder."""
    from browser import WIDTHS

    found = UNCHANGED_LINE.match(reference)
    if found is None:
        return None
    source = evidence or root
    folder = (source / ".hard-eng/browser").resolve()
    stems = []
    for link in (found[1], found[2]):
        path = (source / link).resolve()
        name = CAPTURE_NAME.fullmatch(path.name)
        if path.parent != folder or name is None:
            return f"the unchanged pair must name captures in .hard-eng/browser, not {link}"
        stems.append(name[1])
    by_image = {
        str(record["image"]): (path, record)
        for path, record in browser_record_files(source)
    }
    for width in WIDTHS:
        if problem := _unchanged_width_problem(
            root,
            by_image,
            stems,
            width,
            head,
            base,
            routes=routes,
            allow_dirty_after=allow_dirty_after,
            min_mtime_ns=min_mtime_ns,
        ):
            return problem
    return None


def on_route(captured: str, route: str) -> bool:
    """Whether a captured page is the route itself or a path, query or fragment below it; a `[name]` segment of the route matches any one path segment; the home route `/` is the home page only."""
    if route == "/":
        return captured == "/" or captured[:2] in ("/?", "/#")
    pattern = "".join(
        "[^/?#]+" if part.startswith("[") else re.escape(part)
        for part in ROUTE_PARAM.split(route)
    )
    found = re.match(pattern, captured)
    return found is not None and (
        found.end() == len(captured)
        or route.endswith("/")
        or captured[found.end()] in "/?#"
    )


def off_surface(captured: str, routes: Sequence[str]) -> bool:
    """Whether a plan names routes and the captured page is none of them."""
    return bool(routes) and not any(on_route(captured, route) for route in routes)


def _stem(record: dict[str, object]) -> str:
    name = CAPTURE_NAME.fullmatch(str(record["image"]))
    return name[1] if name else str(record["image"])


def capture_set_problem(
    root: Path,
    by_image: Mapping[str, tuple[Path, dict[str, object]]],
    stem: str,
    head: str,
    routes: Sequence[str],
    *,
    allow_dirty: bool = False,
    min_mtime_ns: int = 0,
) -> tuple[str | None, set[str]]:
    """Why one capture set is not a clean measured set of the head, plus its image hashes when clean."""
    from browser import WIDTHS
    from capture_fresh import capture_current, not_current_reason

    hashes: set[str] = set()
    for width in WIDTHS:
        entry = by_image.get(f"{stem}-{width}.png")
        if entry is None:
            return (
                f"the After capture {stem} has no measured record at {width} px; capture it at every width",
                set(),
            )
        path, peer = entry
        if off_surface(str(peer.get("route", "")), routes):
            return (
                f"the After capture {peer['image']} is of the page {peer.get('route') or 'unknown'}, but the plan's Surface names {', '.join(routes)}; capture the changed screen",
                set(),
            )
        if not capture_current(root, peer, head, allow_dirty=allow_dirty):
            return (
                f"the After capture {peer['image']} was not taken at the head ({head[:12]}) from a clean tree; commit, then capture again"
                + not_current_reason(root, peer, head),
                set(),
            )
        if allow_dirty and min_mtime_ns and path.stat().st_mtime_ns < min_mtime_ns:
            return (
                f"the measured capture {peer['image']} predates the latest UI edit; run `browser capture` again",
                set(),
            )
        if peer.get("findings"):
            return (
                f"the measured capture {peer['image']} has findings ({_finding_rules(peer)}); fix the screen and capture it again",
                set(),
            )
        hashes.add(str(peer["sha256"]))
    return None, hashes


def measured_digest_problem(
    root: Path,
    head: str,
    digests: Sequence[str],
    routes: Sequence[str] = (),
    *,
    allow_dirty: bool = False,
    min_mtime_ns: int = 0,
    evidence: Path | None = None,
) -> str | None:
    """Each After image, by its digest, is a measured capture that counts at the head (see capture_fresh.capture_current) with no finding, and its name has a record at every width; of several sets with the same image, all that count are judged. Every image that matches no capture is named in one message. `ship` and the local check both judge through this. `root` is the checkout that holds the head; the records are in `evidence` when it is another folder."""
    items = browser_record_files(evidence or root)
    records = [record for _, record in items]
    by_image = {str(record["image"]): (path, record) for path, record in items}
    found = {
        digest: _capture_stems(root, records, digest, head, allow_dirty=allow_dirty)
        for digest in sorted(set(digests))
    }
    if unmatched := [digest[:12] for digest, stems in found.items() if not stems]:
        names = (
            f"an After image (sha256 {unmatched[0]}) matches"
            if len(unmatched) == 1
            else f"{len(unmatched)} After images (sha256 {', '.join(unmatched)}) match"
        )
        return (
            f"{names} no measured capture in .hard-eng/browser; "
            "take After images with `browser capture` or `browser measure`, and draw rings only with --ring"
        )
    for stems in found.values():
        for stem in stems:
            problem, _ = capture_set_problem(
                root,
                by_image,
                stem,
                head,
                routes,
                allow_dirty=allow_dirty,
                min_mtime_ns=min_mtime_ns,
            )
            if problem:
                return problem
    return None


def measured_problem(
    root: Path, head: str, after: list[bytes], routes: Sequence[str] = ()
) -> str | None:
    return measured_digest_problem(root, head, [sha256(data) for data in after], routes)


def _committed_plan_digest(root: Path, head: str, plan: Path | None) -> tuple[str, str]:
    from look import committed_plan_blob

    if plan is None or not plan.is_file():
        return "", ""
    try:
        rel = plan.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return "", ""
    committed = committed_plan_blob(root, head, rel)
    return (rel, sha256(committed)) if committed is not None else (rel, "")


def _plan_mismatch(
    record: dict[str, object], plan_rel: str, plan_digest: str
) -> str | None:
    recorded_plan = record.get("plan")
    if recorded_plan is None:
        return None
    valid = (
        isinstance(recorded_plan, str)
        and bool(recorded_plan)
        and bool(plan_digest)
        and recorded_plan == plan_rel
        and record.get("plan_sha256") == plan_digest
    )
    if valid:
        return None
    return (
        "Look review: the record used a different or uncommitted plan "
        f"({recorded_plan}); run `look` with this PR's committed plan"
    )


def _look_rules_problem(
    record: dict[str, object], wanted: list[str], *, require_design: bool = False
) -> str | None:
    from plans import split_rule_line

    lines = cast(list[str], record.get("rules", []))
    parsed = [split_rule_line(line) for line in lines]
    if [item[0] for item in parsed] != wanted or any(
        item[1] == "Fail" for item in parsed
    ):
        return "Look review: the record lacks a line for each Usability rule or holds a Fail; run `look` again"
    if require_design and any(
        item[0] == "Design system" and item[1] == "N/A" for item in parsed
    ):
        return "Look review: Design system cannot be N/A when DESIGN.md is present; run `look` again"
    return None


def look_base_problem(
    record: dict[str, object], head: str, expected_design: str, wanted: list[str]
) -> str | None:
    if record.get("outcome") != "clean":
        return f"Look review: the record for {head[:12]} is {record.get('outcome')}; fix the screen and run `look` again"
    if expected_design and record.get("design_doc") != expected_design:
        return "Look review: the record did not judge against the current DESIGN.md; run `look` again"
    return _look_rules_problem(record, wanted, require_design=bool(expected_design))


def look_record_problem(
    record: dict[str, object],
    head: str,
    body: str,
    after: list[bytes],
    root: Path | None = None,
    plan_rel: str = "",
    plan_digest: str = "",
) -> str | None:
    """Why one look record does not back the PR: not clean, stale design doc, mismatched plan, lacking an After image or a rule line, or not the block in the body."""
    import look
    from plans import usability_rules

    if problem := _plan_mismatch(record, plan_rel, plan_digest):
        return problem
    expected = look.design_hash(root, head) if root is not None else ""
    if problem := look_base_problem(
        record, head, expected, [name for name, _ in usability_rules()]
    ):
        return problem
    images = cast(list[dict[str, object]], record.get("images", []))
    hashes = {item["sha256"] for item in images}
    if missing := [d for d in map(sha256, after) if d not in hashes]:
        return f"Look review: the record does not cover the After image {missing[0][:12]}; run `look` on the After images"
    if problem := look.block_problem(body, len(after)):
        return f"Look review: {problem}"
    if look.block_text(record) not in body.replace("\r\n", "\n"):
        return "Look review: the PR block is not the block of this head's record; paste the block that `look` printed"
    return None


def look_problem(
    root: Path,
    head: str,
    body: str,
    after: list[bytes],
    plan_rel: str = "",
    plan_digest: str = "",
    full_read: str | None = None,
) -> str | None:
    """A clean look record for this head that covers each After image, and a PR block that matches it; with `full_read` (the commit where the branch left the base, or empty when unknown), also one look run on this branch that read all of them with no reuse."""
    from look_records import full_read_problem, records_for

    records = records_for(root, head)
    if not records:
        return f"Look review: no record for {head[:12]}; run `python3 .hooks/hard-eng.py look <After images>` and paste its block into the PR body"
    problems = [
        look_record_problem(r, head, body, after, root, plan_rel, plan_digest)
        for r in records
    ]
    if None not in problems:
        return problems[0]
    if full_read is None:
        return None
    backing = records[problems.index(None)]
    return full_read_problem(
        root, head, backing, [sha256(data) for data in after], full_read
    )


def is_native(visible: list[str]) -> bool:
    return bool(visible) and all(name.endswith(NATIVE) for name in visible)


def surface_routes(plan_text: str) -> list[str]:
    """Every route that the plan's `Surface: Existing — /a, /b and /c, rendered by ...` line names, or an empty list."""
    found = SURFACE_ROUTES.search(reference_section(plan_text))
    return ROUTE_TOKEN.findall(found[1]) if found else []


def evidence_problem(
    root: Path,
    head: str,
    body: str,
    after: list[bytes],
    visible: list[str],
    routes: Sequence[str] = (),
    plan_rel: str = "",
    plan_digest: str = "",
    full_read: str | None = None,
) -> str | None:
    if not is_native(visible) and (
        problem := measured_problem(root, head, after, routes)
    ):
        return problem
    return look_problem(root, head, body, after, plan_rel, plan_digest, full_read)


def ship_problem(
    root: Path,
    head: str,
    body: str,
    files: list[dict[str, object]],
    patterns: list[str],
    plan_text: str,
    after_urls: list[str],
    base_ref: str,
    videos: int = 0,
    base_sha: str | None = None,
    plan_rel: str = "",
    plan_digest: str = "",
    full_read: bool = False,
) -> str | None:
    """What the PR lacks of screen evidence for its visible changes; None when the checks pass. `full_read` also needs one look run on this branch, after it left the base, that read every After image with no reuse."""
    from gate_config import generated_sources
    from ship_evidence import UI_APPEARANCE_UNCHANGED

    changes = []
    for item in files:
        for name, is_new in ui_names(item, patterns):
            patch = item.get("patch") if is_new else None
            local = root / name
            text = local.read_text(errors="replace") if local.is_file() else None
            changes.append(
                Change(name, patch if isinstance(patch, str) else None, text)
            )
    visible = visible_files(changes)
    visible = [name for name in visible if name not in generated_sources(root, visible)]
    note = bool(UI_APPEARANCE_UNCHANGED.search(body))
    if problem := reference_problem(plan_text, visible, body, note):
        return problem
    unchanged = visible and UNCHANGED_LINE.match(reference_section(plan_text))
    if unchanged and (
        problem := unchanged_problem(
            root,
            reference_section(plan_text),
            head,
            merge_base(root, base_ref, head=head, base_sha=base_sha),
        )
    ):
        return problem
    if problem := guideline_problem(
        root, [name for name in visible if (root / name).is_file()]
    ):
        return problem
    if videos and not after_urls and visible and not is_native(visible):
        return "the After is a video only; a web change also needs a measured After image, which `browser capture` writes at every width"
    after = [download(root, url) for url in after_urls]
    if not after:
        return None
    pr_files = {str(item["filename"]) for item in files}
    verified_digest = plan_digest if plan_rel and plan_rel in pr_files else ""
    return evidence_problem(
        root,
        head,
        body,
        after,
        visible,
        surface_routes(plan_text),
        plan_rel,
        verified_digest,
        merge_base(root, base_ref, head=head, base_sha=base_sha) if full_read else None,
    )


def changed_files(
    root: Path, owner: str, name: str, number: int
) -> list[dict[str, JsonValue]]:
    """The PR's files from the API, each with its name, its old name when renamed and its patch."""
    from shipping import ShippingError, _api_items

    endpoint = f"repos/{owner}/{name}/pulls/{number}/files?per_page=100"
    items = _api_items(root, endpoint, "files", "PR files query")
    for item in items:
        filename = item.get("filename")
        if not isinstance(filename, str) or not filename.strip():
            raise ShippingError("PR files query has an invalid filename")
        previous = item.get("previous_filename")
        if previous is not None and (
            not isinstance(previous, str) or not previous.strip()
        ):
            raise ShippingError("PR files query has an invalid previous filename")
    return items


def file_names(files: list[dict[str, JsonValue]], patterns: list[str]) -> list[str]:
    """The new name of each changed file, and the old name of each renamed one, that is a UI file."""
    names: set[str] = set()
    for item in files:
        names.add(cast(str, item["filename"]))
        if item.get("previous_filename") is not None:
            names.add(cast(str, item["previous_filename"]))
    return sorted(name for name in names if matches(name, patterns))


def check_attachment(root: Path, url: str) -> str:
    """The content type of a PR attachment on GitHub; refuses a missing, empty or non-image, non-video one."""
    from shipping import ShippingError, gh

    parsed = urlparse(url)
    if (
        parsed.scheme != "https"
        or parsed.hostname != "github.com"
        or parsed.query
        or parsed.fragment
        or not parsed.path.startswith("/user-attachments/assets/")
    ):
        raise ShippingError("UI evidence URL is not an allowed GitHub attachment")
    # Signed attachment redirects can reject HEAD; keep binary data out of stdout.
    request = ("api", "--method", "GET", "--include", "--silent")
    try:
        response = gh(root, *request, "-H", "Range: bytes=0-0", url)
    except ShippingError:
        # GitHub can time out ranged requests while a plain GET succeeds.
        try:
            response = gh(root, *request, url)
        except ShippingError as error:
            raise ShippingError(
                f"UI evidence attachment is unavailable: {url} ({error})"
            ) from error
    statuses = HTTP_STATUS_LINE.findall(response)
    if not statuses or not 200 <= int(statuses[-1]) < 300:
        raise ShippingError(f"UI evidence attachment is unavailable: {url}")
    content_types = CONTENT_TYPE_HEADER.findall(response)
    content_type = content_types[-1].lower() if content_types else ""
    if not content_type.startswith(("image/", "video/")):
        raise ShippingError("UI evidence attachment is not image or video")
    lengths = CONTENT_LENGTH_HEADER.findall(response)
    if lengths:
        try:
            if int(lengths[-1]) <= 0:
                raise ValueError
        except ValueError as error:
            raise ShippingError("UI evidence attachment has invalid length") from error
    return content_type


def download(root: Path, url: str) -> bytes:
    """The raw bytes of a PR attachment, fetched with the user's own forge sign-in."""
    from shipping import ShippingError

    if urlparse(url).hostname != "github.com":
        from gitlab_ship import download_gitlab_attachment

        return download_gitlab_attachment(root, url)
    try:
        result = subprocess.run(
            ["gh", "api", "--method", "GET", url],
            cwd=root,
            capture_output=True,
            timeout=120,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ShippingError(
            f"UI evidence attachment cannot be downloaded: {url}"
        ) from error
    if result.returncode != 0 or not result.stdout:
        raise ShippingError(f"UI evidence attachment cannot be downloaded: {url}")
    return result.stdout


def later_base_commits(
    root: Path, merged: str, base_ref: str, head: str, digests: set[str]
) -> tuple[list[str], list[str]]:
    """The commits of the capture and look records of the After images (by digest) that delivered also judges: a later commit that holds the merge commit and is on the remote base branch. The second list says why a commit that is neither the PR head, nor older than the merge commit, nor such a commit is not judged."""
    from look_records import on_branch, record_heads
    from update import COMMIT_ID

    taken = {
        str(record.get("commit"))
        for _, record in browser_record_files(root)
        if record.get("sha256") in digests
    }
    judged: list[str] = []
    refused: list[str] = []
    for commit in sorted(
        name
        for name in taken | record_heads(root, digests)
        if COMMIT_ID.fullmatch(name)
    ):
        if commit in (merged, head) or on_branch(root, commit, merged):
            continue
        if not on_branch(root, merged, commit):
            refused.append(
                f"The capture at {commit[:12]} is not judged: it is not a commit that holds the merge commit ({merged[:12]})."
            )
        elif not on_branch(root, commit, f"refs/remotes/origin/{base_ref}"):
            refused.append(
                f"The capture at {commit[:12]} is not judged: it is not on the remote base branch ({base_ref})."
            )
        else:
            judged.append(commit)
    return judged, refused


class Described(Protocol):
    @property
    def body(self) -> str: ...
    @property
    def head_sha(self) -> str: ...
    @property
    def base_ref(self) -> str: ...


def merged_problem(
    root: Path,
    pull: Described,
    merged: str,
    problem: str,
    judged_at: Callable[[str], str | None],
    after_urls: list[str],
) -> str | None:
    """What a merged PR lacks when its head cannot be judged: None when the same screen evidence passes at the merge commit, or at a later base commit (see later_base_commits); else the head's problem, the route and what each commit lacked."""
    notes: list[str] = []
    if merged != pull.head_sha:
        at_merge = judged_at(merged)
        if at_merge is None:
            return None
        if at_merge != problem:
            notes.append(f"At the merge commit: {at_merge}")
    try:
        digests = {sha256(download(root, url)) for url in after_urls}
    except ValueError:
        digests = set()
    later, refused = later_base_commits(
        root, merged, pull.base_ref, pull.head_sha, digests
    )
    for commit in later:
        at_later = judged_at(commit)
        if at_later is None:
            return None
        notes.append(f"At the later base commit ({commit[:12]}): {at_later}")
    route = MERGE_ROUTE.format(commit=merged[:12])
    return " ".join([f"{problem}. {route}", *notes, *refused])


def ui_evidence(
    root: Path,
    pull: Described,
    files: list[dict[str, JsonValue]],
    patterns: list[str],
    plan: Path | None,
    check_attachment: Callable[[Path, str], str],
    merged: str | None = None,
    gitlab: tuple[str, str | None] | None = None,
) -> None:
    """Raise ValueError when a PR that changes a UI file lacks its screen evidence. `merged` is the merge commit of a PR that is already merged (the delivered stage); without it the stage is ready, which also needs one full look read. A merged PR whose head cannot be captured again is judged a second time at the merge commit."""
    from ship_evidence import attachment_urls

    try:
        urls = attachment_urls(
            pull.body, file_names(files, patterns), patterns, gitlab=gitlab
        )
        kinds = {url: check_attachment(root, url) for url in urls}
    except ValueError as error:
        if not merged:
            raise
        raise ValueError(
            f"{error}. {MERGE_ROUTE.format(commit=merged[:12])}"
        ) from error
    final = urls[len(urls) // 2 :]
    after = [url for url in final if kinds[url].startswith("image/")]
    videos = sum(kinds[url].startswith("video/") for url in final)
    plan_text = plan.read_text() if plan is not None and plan.is_file() else ""

    def judged_at(commit: str) -> str | None:
        plan_rel, plan_digest = _committed_plan_digest(root, commit, plan)
        try:
            return ship_problem(
                root,
                commit,
                pull.body,
                cast(list[dict[str, object]], files),
                patterns,
                plan_text,
                after,
                pull.base_ref,
                videos,
                base_sha=getattr(pull, "base_sha", None),
                plan_rel=plan_rel,
                plan_digest=plan_digest,
                full_read=merged is None,
            )
        except ValueError as error:
            if merged is None:
                raise
            return str(error)

    problem = judged_at(pull.head_sha)
    if problem and merged:
        problem = merged_problem(root, pull, merged, problem, judged_at, after)
    if problem:
        raise ValueError(f"UI evidence: {problem}")
