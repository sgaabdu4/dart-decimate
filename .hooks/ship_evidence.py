"""Select PR attachments from declared, inspected visual comparison evidence."""

import fnmatch
import re
from urllib.parse import urlparse

BEFORE_AFTER_LABEL = re.compile(r"(?m)^\s*(?:Before|After):")
UI_APPEARANCE_UNCHANGED = re.compile(
    r"^UI appearance: unchanged(?:[ \t]*—[ \t]*(.*))?$", re.MULTILINE
)

_ASSET_URL = r"https://github\.com/user-attachments/assets/[^)\s?#]+"
_BEFORE = re.compile(
    rf"^\s*Before:\s*!\[[^\]\r\n]*\]\(({_ASSET_URL})\)\s*$",
    re.MULTILINE,
)
_AFTER = re.compile(
    rf"^\s*After:\s*!\[[^\]\r\n]*\]\(({_ASSET_URL})\)\s*$",
    re.MULTILINE,
)
_RAW_BEFORE = re.compile(
    rf"^[ \t]*Before:[ \t]*\r?\n(?:[ \t]*\r?\n)*[ \t]*({_ASSET_URL})[ \t]*\r?$",
    re.MULTILINE,
)
_RAW_AFTER = re.compile(
    rf"^[ \t]*After:[ \t]*\r?\n(?:[ \t]*\r?\n)*[ \t]*({_ASSET_URL})[ \t]*\r?$",
    re.MULTILINE,
)


_GL_UPLOAD_ABS = r"https://[^/\s?#]+/(?:[^)\s?#]+/)?(?:-/project/\d+/)?uploads/[0-9a-f]{32}/[^)\s?#]+"
_GL_UPLOAD_REL = r"/(?:-/project/\d+/)?uploads/[0-9a-f]{32}/[^)\s?#]+"
_GL_UPLOAD_URL = rf"(?:{_GL_UPLOAD_ABS}|{_GL_UPLOAD_REL})"
_GL_BEFORE = re.compile(
    rf"^\s*Before:\s*!\[[^\]\r\n]*\]\(({_GL_UPLOAD_URL})\)\s*$",
    re.MULTILINE,
)
_GL_AFTER = re.compile(
    rf"^\s*After:\s*!\[[^\]\r\n]*\]\(({_GL_UPLOAD_URL})\)\s*$",
    re.MULTILINE,
)
_GL_RAW_BEFORE = re.compile(
    rf"^[ \t]*Before:[ \t]*\r?\n(?:[ \t]*\r?\n)*[ \t]*({_GL_UPLOAD_URL})[ \t]*\r?$",
    re.MULTILINE,
)
_GL_RAW_AFTER = re.compile(
    rf"^[ \t]*After:[ \t]*\r?\n(?:[ \t]*\r?\n)*[ \t]*({_GL_UPLOAD_URL})[ \t]*\r?$",
    re.MULTILINE,
)


def _resolve_gitlab_urls(
    urls: list[str], gitlab_host: str, gitlab_project: str | None
) -> list[str]:
    host = gitlab_host.lower().removesuffix(":443")
    resolved: list[str] = []
    for url in urls:
        if url.startswith("/-/project/"):
            resolved.append(f"https://{host}{url}")
        elif url.startswith("/uploads/"):
            proj = f"/{gitlab_project.strip('/')}" if gitlab_project else ""
            resolved.append(f"https://{host}{proj}{url}")
        elif url.lower().startswith("https://"):
            parsed = urlparse(url)
            url_host = parsed.netloc.lower().removesuffix(":443")
            if url_host == host:
                resolved.append(f"https://{host}{parsed.path}")
    return resolved


def attachment_urls(
    body: str,
    paths: list[str],
    patterns: list[str],
    *,
    gitlab_host: str | None = None,
    gitlab_project: str | None = None,
    gitlab: tuple[str, str | None] | None = None,
) -> list[str]:
    if gitlab is not None:
        gitlab_host, gitlab_project = gitlab
    if not any(
        fnmatch.fnmatchcase(path, pattern) for path in paths for pattern in patterns
    ):
        return []
    unchanged = UI_APPEARANCE_UNCHANGED.findall(body)
    if unchanged:
        if (
            len(unchanged) != 1
            or not unchanged[0].strip()
            or BEFORE_AFTER_LABEL.search(body)
        ):
            raise ValueError(
                "Unchanged UI requires one comparison note and no Before/After attachments"
            )
        return []
    if gitlab_host is not None:
        before = _resolve_gitlab_urls(
            _GL_BEFORE.findall(body) + _GL_RAW_BEFORE.findall(body),
            gitlab_host,
            gitlab_project,
        )
        after = _resolve_gitlab_urls(
            _GL_AFTER.findall(body) + _GL_RAW_AFTER.findall(body),
            gitlab_host,
            gitlab_project,
        )
    else:
        before = _BEFORE.findall(body) + _RAW_BEFORE.findall(body)
        after = _AFTER.findall(body) + _RAW_AFTER.findall(body)
    urls = before + after
    if not before or len(before) != len(after) or len(set(urls)) != len(urls):
        upload_hint = (
            "Upload with GitLab MR attachments or `glab api -X POST projects/:id/uploads -F file=@<path>` "
            "and place the returned `/uploads/...` links under `Before:`/`After:` with "
            "`glab mr update <iid> --description-file <body.md>` (`glab mr update --attach` appends unlabelled links at the end) "
            if gitlab_host is not None
            else "Upload with `gh pr edit <url> --body-file <body.md> --attach <before> --attach <after>` "
        )
        raise ValueError(
            "UI changes require distinct Before and After attachments or an explained unchanged appearance. "
            "The body needs a `Before:` line and an `After:` line, each followed by its image or video "
            "(a local path in the body file before `--attach`, or an uploaded asset). "
            "An `--attach` with no labelled local reference appends unlabelled images that do not count. "
            + upload_hint
            + "(he-ship checks: UI evidence in the PR)"
        )
    return urls
