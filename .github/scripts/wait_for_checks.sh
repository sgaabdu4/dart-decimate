#!/usr/bin/env bash
# The release waits here for the runs of ci.yml and project.yml of the pushed commit, and stops when one did not pass.
set -euo pipefail

: "${GITHUB_REPOSITORY:?}" "${GITHUB_SHA:?}"
query="runs?head_sha=${GITHUB_SHA}&event=push&branch=main&per_page=1"
states="no run yet"
for ((try = 1; try <= ${CHECKS_TRIES:-120}; try++)); do
  states=""
  passed=0
  failed=""
  for workflow in ci.yml project.yml; do
    state="$(gh api "repos/${GITHUB_REPOSITORY}/actions/workflows/$workflow/$query" --jq '.workflow_runs[0] | if . == null then "no run yet" else "\(.status) \(.conclusion)" end' || echo "no answer")"
    states+="${states:+, }$workflow: $state"
    case "$state" in
      "completed success") passed=$((passed + 1)) ;;
      completed*) failed=yes ;;
    esac
  done
  if [[ $passed -eq 2 ]]; then
    echo "The checks of $GITHUB_SHA passed."
    exit 0
  fi
  [[ -z $failed ]] || break
  sleep "${CHECKS_SECONDS_BETWEEN:-20}"
done
echo "::error::The checks of $GITHUB_SHA did not pass: $states" >&2
exit 1
